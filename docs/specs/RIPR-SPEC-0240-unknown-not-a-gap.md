# RIPR-SPEC-0240: Unknown, not a gap

Status: proposed

Owner: product-swarm

Created: 2026-10-04

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- release-0.11 trustworthy-verdicts scoreboard

Linked issues:

- #5327 (serde `format_u8` false gap), #5432 (sibling-arm oracles),
  #9442 and #9443 (owners reached without a placeable call),
  #11985 (TypeScript workspace byte limits cannot establish a missing test)

Linked PRs:

- #5318 (labeled Rust verdict corpus), #5359 (typed assertion refusals),
  #5416 (this spec)

Support-tier impact:

- None.
- This narrows when Rust and TypeScript/JavaScript findings claim a gap. It does not promote a
  language, surface, or gate.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- Add one `static_limit_kind` value and one `stop_reason` value to
  `policy/output_contracts.txt`, `docs/OUTPUT_SCHEMA.md`, and
  `docs/STATIC_LIMITS.md`. The JSON schema version does not change; the
  values are additive.

## Problem

`reachable_unrevealed` tells a developer that the tests reaching a change do
not check it, and routes repair work. ripr reports it when every related
`assert_eq!` was refused, including refusals that only say ripr could not read
the evidence. On the labeled verdict corpus
([RIPR-SPEC-0219](RIPR-SPEC-0219-labeled-rust-verdict-corpus.md)) serde
`format_u8` is reported as a gap: `test_format_u8` checks all 256 values, but
it carries a feature `cfg` that ripr does not evaluate, so its `assert_eq!` was
refused.

A wrong actionable signal costs more than a missed advisory: the developer
digs, finds the test, and stops trusting the next finding.

## Behavior

A gap is a negative existential claim, so it needs a negative step that ripr
established from evidence it read. When the step rests on an analyzer limit,
the finding is an unknown that names the limit.

[RIPR-SPEC-0197](RIPR-SPEC-0197-owner-return-pins.md) records why each related
`assert_eq!` was refused (`AssertionRefusal`).
`AssertionRefusal::is_analyzer_limit` splits the refusals in two:

| Analyzer limit (gap withheld) | Shape that can keep the assertion from discriminating (gap kept) |
| --- | --- |
| lexical fallback, unparsed file, stale source | `if` branch or other conditional path |
| unplaced module, `include!`d file | closure that may not run or may exit early |
| unidentified test (also the fallback when no gate explains a refusal), `async fn` test | macro operand that may leave the test |
| a macro ripr does not expand, when neither the call nor a definition in the same file spells an exit (#20465) | such a macro when one does: `return`, `break`, `continue`, `yield`, `?`, `exit`, `abort` or a panicking macro; a call whose operands hold the assertion, which it may discard; or another crate's macro named like a standard assertion (`similar_asserts::assert_eq!`), which may compare nothing |
| any other test attribute: a feature `cfg`, `#[rstest]` | `#[ignore]`, `#[should_panic]`, or a `cfg`/`cfg_attr` the shared evaluator (`attribute_test_build_availability`) reads as disabled in every test build |
| an assertion in a loop, branch or other conditional path of a same-file check helper the test calls; the refusal names the helper and the construct (#20463) | the same path in the test body itself |
| the same assertion spelled twice on one line | test nested in a function body; gated enclosing module or gated `mod` declaration |
| a binding that only may rebind the macro: foreign glob, unresolved `#[macro_use]`, macro argument, unparsed file, `no_implicit_prelude`, no site found | a `macro_rules!`/`macro` definition or `use` of the name in reach |

An attribute that cannot change whether or how the body runs (a lint level
such as `#[allow(..)]`, `#[doc = ".."]`, `#[inline]`, `#[must_use]`,
`#[track_caller]`, a `rustfmt::` or `clippy::` tool attribute) refuses
nothing: the test keeps the owner pin, in any position beside `#[test]`. A bare
built-in name that an import or `extern crate .. as` rebinds in the test's
module does not count as the built-in, and refuses as any other attribute does.

The right column is what the compiled runtime controls in
`crates/ripr/tests/owner_pin_execution.rs` prove are real gaps (the assertion
never runs, or runs as something else), plus attributes that decide the
outcome whatever the assertion does. The syntax scan names an
outcome-settling attribute as the refusal wherever it sits among the test's
attributes, ahead of `async` and other attributes, so a feature gate listed
first cannot hide an `#[ignore]`. A gated module stays a gap because
`cfg(any())` is indistinguishable from a feature gate at that refusal, with
one exception (#9643): when every unevaluated `cfg` gate on the test and its
enclosing modules is also carried, spelled identically (whitespace aside), by
the changed owner or its enclosing items in the same file, the test is
compiled whenever the changed code is, and which feature set a run enables is
not known statically. That refusal is an analyzer limit
(`unestablished_cfg_gates_of_fn`): `#[cfg(feature = "v4")] pub mod v4 { fn
stamp .. #[cfg(test)] mod tests { .. } }` reads `static_unknown`, neither a
gap nor credit. A gate only the test carries (the default run never compiles
the test), a different gate, a provably disabled gate (`cfg(any())`), a
`cfg_attr` or unreadable gate, an owner in another file and an `#[ignore]`
test keep the gap. The out-of-line form follows the same rule (#14463): when
the test's file is refused because a `mod name;` declaration on its module
chain carries only `cfg` gates ripr cannot evaluate, and the changed owner's
file is reached through that same declaration on a single module chain, the
refusal is an analyzer limit, provided every other declaration on the test's
chain is either shared with the owner or available in every test build (no
attribute, or `cfg(test)`), the test's in-file `cfg` gates are a subset of
the owner's, and the test's own reading of each assertion past that refusal is
admitted or itself an analyzer limit. `#[cfg(feature = "v4")] mod v4;` with the owner
and its tests in `src/v4.rs`, or in sibling files under `src/v4/`, reads
`static_unknown`, also when another `mod` shares the declaration's line (the
declaration is matched by its name and line). A gated declaration only the test's chain carries (alone or
below a shared one), an inline gate only the test's module carries, owner and
test under different gated declarations, and a provably disabled declaration
gate (`cfg(any())`) keep the gap.
A plain `#[cfg(..)]` that is provably true under the test file's own package's
default features is no refusal at all (#8780): a plain `cargo test` compiles
the test, so its assertions are read like an ungated test's, whether the gate
sits on the test, an enclosing inline module, the file, or the `mod name;`
declaration that mounts the test's file (#14116; the declaration's gate is
read with the default features of the declaring file's own package). The feature set and
the evaluator are the ones [RIPR-SPEC-0279](RIPR-SPEC-0279-rust-doc-examples-as-tests.md)
uses for doc examples (`MemberCrates::default_test_features`,
`test_gate_is_default_enabled`), with `test` as the build's own flag: a
feature outside the default closure, a negation, a target or custom atom, a
`cfg_attr` and an unreadable manifest resolve nothing and keep the readings
above. One negation resolves (#17399): `not(P)` where `P` is false on every
native host, that is `target_family = "wasm"`, `target_arch = "wasm32"` or
`"wasm64"`, an `any(..)` of only those, or an `all(..)` holding one. One target
gate resolves (#22552): an `any(..)` that names both `unix` and `windows`, bare or
as `target_family` values, since every native host is one of the two; a gate on
one family alone resolves nothing. A plain
`cargo test` builds for the host unless Cargo is told otherwise, so the test
is compiled. The rule applies only when nothing visible to the analysis may
select another target: `CARGO_BUILD_TARGET` is unset, and no
`.cargo/config` / `.cargo/config.toml` at the root, an ancestor or the Cargo
home sets `[build] target`, has a top-level `include` key (#17877: Cargo
merges the named files, any of which may set the target, and they are not
read) or fails to read or parse
(`cargo_configuration_may_select_a_target`, the inputs the seam cache key
already binds). A `--target` on a CI command line is not visible and is not
modelled; ripr reads the plain host `cargo test`.
Under the same condition an outer `#[cfg_attr(P, ..)]` on a test, with `P`
false on every native host, is dropped by the host build, so it is no refusal
either (#20686): `#[test] #[cfg_attr(target_family = "wasm",
wasm_bindgen_test)]` is read as a plain `#[test]`. It stays a refusal when it
would apply `test` or a path ending in `::test`, since that function is no test
on the host.
Under the same native-host condition the positive form is read too
(#17829): an item under a plain outer `#[cfg(P)]`, with `P` false on every
native host as above, is not compiled, so it is treated as absent in two
places. A `use .. as test` under such a gate, on the import or on a module
around it, does not rebind `#[test]`
(`#[cfg(all(target_family = "wasm", not(target_os = "wasi")))] use
wasm_bindgen_test::wasm_bindgen_test as test;`). A macro call or macro
definition under such a gate splices nothing into an integration test's crate
root, so `krate::Ty::new()` there still names the library's type
(`wasm_bindgen_test_configure!(run_in_browser);`). An inner `#![cfg(..)]`, a
`cfg_attr`, `extern crate .. as test`, `include!` and every other gate keep
their refusals, and no other reader of the file treats the item as absent.
`cfg(false)` is read through the same shared evaluator, which does not yet
evaluate the literal, so a test gated only by it is withheld rather than kept.
Likewise `#[cfg_attr(test, ignore)]` and `#[cfg_attr(test, should_panic)]`
are not yet read as settling the outcome: the evaluator treats the introduced
attribute as ordinary, so the gap is withheld. Both cases err toward an
honest unknown, never toward a false gap. The atom `miri` is off: only the
Miri interpreter sets it, so `#[cfg_attr(miri, ignore)]` ignores nothing under
`cargo test` and its test keeps its credit, `#[cfg(not(miri))]` compiles the
test in, and `#[cfg(miri)]` leaves it out (#17332).

An earlier `return` is a gap-keeping shape, with one value-guard exception
(trap-tally-reached-assert-control). The assertion is `assert_eq!(call, e)`
with `e` an integer literal. The test body's only `return` (outside closures
and nested items) is the whole body of a root statement
`if call <op> k { return; }` with no `else`, where `call` is the same text and one bare call `name(..)` (no path,
receiver or projection around it),
`k` is an integer literal and `<op>` is one comparison. If that condition
does not hold at `e` and also spares at least one wrong value, the
assertion runs for the value it expects and for some value it rejects, and
which one a mutant returns is a value ripr does not evaluate. A `!=` guard
spares no wrong value: the assertion runs only when it passes, so it stays a
certain gap. ripr does not know the integer type, so a neighbour of `e`
counts only when the guard's own threshold holds it (`> k` with `e < k`
spares `e + 1`) or every type holding `e` holds it: `e - 1` for `e >= 1`
or a negative `e` above every signed minimum, `e + 1` for an `e` that is no
type's maximum. `if count() > 0 { return; }` before
`assert_eq!(count(), 0)` therefore stays a gap. An `==` guard spares every
wrong value but `k`, including a default-like `k` such as `0` (#7932 tally
review). `AssertionRefusal::ValueGuard` is then an analyzer limit, and the
classifier counts it only when `call` is the owner's call. When the
condition holds at `e`, this exception does not apply and the existing
guarded-return refusal stands: its twin `trap-steps-early-return`
(`if steps(2) < 1000 { return; }` before `assert_eq!(steps(2), 14)`, which
also returns early for every wrong value below 1000) stays
`reachable_unrevealed`. A guard that holds at `e` but at no wrong value
(`== e`) lets every wrong value reach the assertion, so it is the same
analyzer limit (#7044): `AssertionRefusal::ValueGuard` with
`fires_at_expected`, disclosed as returning only at the value the assertion
expects rather than as sparing it. A call with a
string or char literal argument stays out, since matching the guard's
call ignores whitespace. Both cases' labeled mutants were run (runtime mutant
kill truth in the verdict corpus). An unconditional `return;` before the
assertion, which the runtime controls pin, is untouched.

The refusal scope covers only related tests that could have credited an
oracle (`oracle_crediting_relations`, shared with reveal): a name-only
relation does not count while a reach-bearing test exists.

For a string-valued predicate, a shared reason literal in an unrelated
same-file/module assertion cannot supply observation or discrimination while
an actual owner-reaching test exists (#7763). Keep that assertion visible with
`no_call_path`. A possible opaque or transitive owner call retains the existing
allowance. This does not resolve formatted/local input activation or turn a
runtime validation bypass rejection into static exposure.

The same scope applies to every value family (#9167): a same-file/module test
that calls nothing reaching the owner, with no opaque macro, supplies no
observation or discrimination while another related test reaches the owner. A
reaching test with no assertion therefore yields `reachable_unrevealed`, and the
unrelated assertion stays visible as `no_call_path`. A test that reaches the
owner through a helper keeps its credit.

A same-file/module test "may reach" the owner through a call ripr does not
index (a std or dependency method such as `to_string`) only when the owner is,
or is reached from, a trait method or a function of unknown container (#17469).
Unindexed code reaches crate code only through such a method, so without one
a derived `Size::default()` or a std `iter().sum()` in an unrelated test does
not keep that test's exact assertion credited. A real cargo-mutants mutant on
bytesize (`size * EB` to `size + EB`) survived while that credit read
`exposed`.

For a changed Rust field assignment, the producer may also account for uses
of the owner itself (#16213). In a dependency-closed, single-source library with
no opaque expansion, a unique inherent method can have every use accounted
for by a direct statement in a private unit test whose name appears only at
its declaration. An unindexed call in a different test, such as a derived
constructor or a test helper, then supplies no path to that method. A use as a function value, a test called as a helper, or an
unread source boundary withholds this evidence. Derived construction alone
does not establish what code the fields' defaults run.

The classifier marks a `reachable_unrevealed` finding whose observe summary is
`rust_assertion_context_unestablished` when it has at least one refused related
`assert_eq!` and every one is an analyzer limit.
`analysis::classify::gap_admission::withhold_unsupported_gap` is the single
owner of the decision. It runs last in the Rust limit post-pass
(`apply_probe_and_oracle_limits`, diff and repo mode), after every
producer-named limit, consumes the marker, and applies only when the finding is
still `reachable_unrevealed` with `observe` `no` and no `static_limit_kind`.

A matching finding becomes:

- `classification`: `static_unknown`;
- `static_limit_kind`: `rust_assertion_context_unresolved`;
- `stop_reasons`: `gap_evidence_unresolved`, once;
- `confidence`: rescored for `static_unknown`, which drops the bonus a gap
  earns; a lower score from an earlier limit pass is kept;
- `missing`: the limit's one-sentence description, replacing the absence
  lines that stated the withheld claim;
- `activation.missing_discriminators`: empty, so no repair placement, repair
  card, or agent packet is built from a withheld gap;
- `evidence`: a `gap_withheld: reachable_unrevealed is not claimed; ...` line
  plus the RIPR-SPEC-0114 limitation detail lines (last established edge
  naming up to three related tests, first unresolved edge, analyzer route
  `analysis/classify/gap-admission`, non-claim). The RIPR-SPEC-0197
  `assertion not credited:` line stays and says why;
- `recommended_next_step`: names the related tests and says ripr does not
  report a gap.

The stage evidence is unchanged, so `evidence_path` still shows what ripr
read. The rule never upgrades a class.

### The by-hand step of a Python finding behind a named limit

A Python finding with a `static_limit_kind`, no producer step and no repair card
has one step left: check by hand whether a test observes the change. JSON
(`recommended_next_step` and its alias `suggested_next_action`), SARIF, GitHub
annotations, `ripr context` and MCP name that step in the words of the agent
`stop=` line, from one owner, `output/next_step.rs::python_limit_step` (#22810).
The human view words it in `Safe next action` and does not repeat it. An
`exposed` finding, a line that the change removed and a finding without a named
limit keep an empty step.

### Panic outcome of a `#[should_panic]` test

A `#[should_panic]` test with no assertion still has an oracle: it fails
when the code it runs does not panic. ripr reads such a test as having no
assertion, so a changed panic guard (`if index >= 100 { panic!(..) }`)
reached only by that test read as a certain gap even when every mutant that
stops the panic fails it. `gap_admission::withhold_should_panic_gap` withholds
that gap under `rust_panic_outcome_unresolved` when all of these hold:

- the finding is `reachable_unrevealed` with no `static_limit_kind`;
- the changed line is inside the owner function, and the owner's body
  (comments and strings masked) invokes a panicking macro (`name!(`,
  `name![` or `name!{`) (`panic!`,
  `unreachable!`, `todo!`, `unimplemented!`, `assert!`, `assert_eq!`,
  `assert_ne!` or a `debug_assert` form) on the changed line or after it;
- a related test with a `direct_owner_call` relation has no assertion and
  carries `#[should_panic]` without `#[ignore]`, either bare, with
  `expected = ""` (which matches any message), or with `expected = ".."`
  whose text is in a string literal argument of a panicking macro invoked
  on or after the changed line. A literal elsewhere in the owner does not
  count, and neither does a `format!` template. Other attribute forms
  (`#[should_panic = ".."]`, a raw string, `cfg_attr`) keep the gap.

It runs in `apply_probe_and_oracle_limits` after the log-capture limit and
before `withhold_unsupported_gap`, and writes the finding the same way, with
`next_step` naming the tests. The panic is not credited: a bare
`#[should_panic]` also passes on a panic from another callee, so its twin
`trap-row-of-unrelated-panic` (`Grid::new(0)` panics first) moves from gap
to limited, which its case accepts. An `expected` message the owner never
raises on or after the changed line, a change after the owner's last panic,
an owner with no panicking macro, a test without `#[should_panic]`, and a
`#[should_panic]` test with an assertion, and an ignored test keep the gap; only the matching
test's start line binds it to its related row.
`spec0227-check-variant-should-panic` is untouched: it reads as
`weakly_exposed` (the test's `unwrap`), and its owner has no panicking macro.
A panicking macro inside a nested `fn`, closure or `macro_rules!` in the
owner still counts; that over-reads toward `static_unknown`, never toward a
gap or credit.

Repository seam evidence carries the same `rust_panic_outcome_unresolved`
limitation in its discrimination summary. The shared static-limitation decision
honors that producer marker even when every stage remains `yes` or `no`.
Pilot ranking and agent brief selection withhold the seam, matching repair
eligibility, and pilot counts it among withheld static limitations. The evidence
record and its canonical item retain the original stage, state and reason with
category `rust_panic_outcome_unresolved` and repair route
`analysis/oracle-semantics-audit-fixes`. The raw seam class and stage states stay
unchanged. Ordinary unmarked gaps and weak asserting controls remain eligible
for selection. A pilot with only these limitations names the withheld work and
provides no repair, after-snapshot or outcome command (#12977).

The full and compact producers reserve the exact
`rust_panic_outcome_unresolved: ` prefix of the discrimination summary
(#13291). `names_static_limit` is the common authority for pilot, brief,
repair admission and the typed limitation row. A matching test name, a code
mention in another stage, or a token later in a summary supplies no marker.
The panic producer retains the deciding tests and original discrimination
summary after the prefix. It runs before the field-snapshot adapter, which
preserves an established panic marker and its reason rather than obscuring
it with a second prefix. This changes no grip class or stage state and grants
no new observation, panic or snapshot credit.

### Edits of a panic's text alone (#21007)

`v.pop().expect("a")` returns the same value whatever its text is, so an
assertion on the returned value does not discriminate an edit of that text,
however exact it is. When a changed line differs from the line it replaces only
in the string literal of an `.expect("..")` or `.expect_err("..")` call, or in
the swap between such a call and `unwrap()` / `unwrap_err()`, the discriminate
stage stays `weak`, the finding stays below `exposed`, the missing check names
the panic text (`panic_text_unread`), and the next step says that no test is
needed when the text does not matter.

The reading only withholds credit, and it is off when:

- a related test reads the text: a string literal in the test or its attributes
  is in one of the two texts and not in the other, or the test calls
  `catch_unwind`. `#[should_panic(expected = "..")]` holds when the panic
  contains its text, so an expected text that is in both reads neither. One
  that can run past the end of either text into the `: ` and the error that
  `Result` prints there (`expected = "stack: ParseIntError"`) counts as read;
- the line changes anything else, or its old text is not paired in the diff;
- the workspace defines a function named like the call (`expect`, `unwrap`),
  which may use its argument for more than a panic;
- the argument is not one plain string literal, or the line starts inside a
  string literal that spans lines.

### Profile-dependent `debug_assert_eq!`

`debug_assert_eq!` runs under the default `cargo test` profile and is
compiled out under `--release` (unless the profile turns debug assertions
back on). A test that pins the owner's result only with it discriminates in
the first profile and never in the second. The parser does not collect the
`debug_` forms as assertion facts, so such a test reads as having no
assertion and the finding as a certain gap.

The decision belongs to the owner-return pin (RIPR-SPEC-0197). The owner-pin
syntax pass records the assertion context of bare `debug_assert_eq!` calls
beside `assert_eq!` and `assert!`, and
`OwnerReturnPin::admits_debug_assert_eq` runs every gate `admits` applies to
`assert_eq!` (owner-side return paths, operand shape, expected value, eager
statement path, earlier returns, `#[should_panic]`, macro bindings) with the
macro spelled `debug_assert_eq`. The classifier records each related
`direct_owner_call` test without `#[ignore]` that it admits
(`ClassifiedProbeEvidence::debug_assert_eq_pins`) and hands them to the
post-pass as an evidence marker. `gap_admission::withhold_debug_assertion_gap`
consumes the marker and withholds a `weakly_exposed` or
`reachable_unrevealed` finding with no `static_limit_kind` under
`rust_debug_assertion_profile_unresolved`, naming those tests. It runs after
the `#[should_panic]` limit and before `withhold_unsupported_gap`. The
admission never credits: the `debug_` facts never enter a test's assertions.

Decision (#8051, reversible): withhold rather than credit. Crediting would
claim a discriminator that a `--release` test run never executes, and ripr
does not read the CI command or the profile settings; keeping the gap would
claim a missing test the default run does have. This matches the corpus
precedent for a production `debug_assert!` (`mined-debug-assert-only-oracle`,
RIPR-SPEC-0219), which scores `static_unknown` as `abstained`.

Two earlier cuts were rejected in review. Collecting `debug_` forms as
parser oracles let predicate, match-arm and field-projection paths credit
them as `exposed` and filled the empty assertion list the `#[should_panic]`
rule requires. A hand-written mirror of the pin's gates read the test body
and kept diverging from it (an `Ok(1)` pin of a changed early `Err` exit,
checks after an earlier `return`, `#[should_panic]` tests, `Some(..)` tails,
`async` owners), withholding gaps the `assert_eq!` twin keeps. The
`debug_assertion_limit` tests pin the twin contract: for each body, the
`debug_assert_eq!` spelling reads as a profile limit exactly where the
`assert_eq!` twin is credited, and keeps a gap otherwise. A `std::`/`core::`
(or `::std::`/`::core::`) qualified `debug_assert_eq!` is read like its
qualified `assert_eq!` twin, under the same `std`-root proof (#7857): a root
the file rebinds, or any other path, is not the standard macro and keeps its
gap (#8637). `debug_assert_ne!` and `debug_assert!` in any form are not read.

### Call-fact budget of a related test line (#8600)

`extract_call_facts` keeps at most 256 distinct callees per source line. A
related test with a line at that budget may have had a call dropped, and the
dropped call may be the test's assertion helper or a second owner call, so a
negative claim over that test's calls is not established. The shared owner
`withhold_call_budget_gap` reads the existing saturation predicate
(`has_saturated_line`); no facts or cache field carries a flag. A
`reachable_unrevealed` or `weakly_exposed` finding with a saturated related
test becomes `static_unknown` under `rust_call_fact_budget` and drops its
absence claims. An `infection_unknown`, `propagation_unknown` or
`static_unknown` finding keeps its class and gains the reason. `exposed`,
`no_static_path`, a finding with a producer-named limit, and a finding whose
related tests have no saturated line are untouched. Exactly 256 is
conservatively limited: it does not prove a call was dropped. Saturation is read over every matched related test before the eight-row render cap trims the rows, and a saturated test's `no_call_path`, `no_assertion`, `missing_input` and `assertion_not_observing` row misses read as `observation_unconfirmed` (`weak_assertion` and `missing_exact_assertion` describe an assertion ripr read and stay). An already-unknown finding drops its call-derived absence lines (no oracle, no discriminator, no exact variant, no boundary input, missing-discriminator values), clears its missing discriminators and replaces its next step, as a withheld gap does. The reason never
raises a class. Scope: the finding surfaces (`check`, JSON, human, SARIF, LSP).

The `repo-exposure-json` seam reading is a separate producer
(`test_grip_evidence`), so it applies the same decision to its stage
evidence through `test_grip_evidence::call_budget`, over the same shared
predicate and the same typed `rust_call_fact_budget` kind. Saturation is read
over every ranked related test before the compact twelve-test cap. A stage
that read `no` or `weak` (activation, propagation, observation,
discrimination) becomes `unknown` and names the reason, and the seam's
missing boundary values are dropped, so a `reachable_unrevealed` or
`weakly_gripped` seam reads as an unknown class (`discrimination_unknown`,
`propagation_unknown`, ...) and its evidence record is `static_limitation`
with a `limitation` canonical item, no repair command, and a
`static_limitations[]` row whose `category` is `rust_call_fact_budget`. An
already-unknown stage keeps its class and gains the reason in its summary.
A strongly gripped seam (every stage `yes`, no missing value), an `ungripped`
seam and a seam whose reach is not `yes` or `weak` are untouched. The compact
reading behind `repo-exposure-summary-json` applies the same function, and the
classified-seam cache generation moved to `1.85` so a warm cache cannot serve
the pre-limit actionable record.

Decision (#8600): an independent empty-slice assertion beside a saturated
slice table stays `infection_unknown`, and ripr does not credit it. The
unsaturated twin with the same independent assertion is also
`infection_unknown`, because a literal-slice call is outside the eager
slice-table family that resolves the boundary; the call-fact budget adds only
the typed reason. Crediting the assertion would be a new table-family rule
that also changes unsaturated inputs, and it would move a finding toward
`exposed` (a clean claim), not toward a repair signal, so it needs its own
corpus and decision. `call_budget_slice_positive.rs` pins the three readings.

### Caller-loop selector domains (#5503)

A table-like owner (`fn max_scalar_value(n: usize) -> u32 { match n { 1 =>
.., 2 => .. } }`) is often called only from a bounded loop inside an
`Iterator::next`, and the test collects the iterator and compares the whole
collection. The classifier sees a shared name token and reads a certain
`weakly_exposed` gap. `caller_loop_selector::withhold_caller_loop_selector_gap`
withholds a `weakly_exposed` or `reachable_unrevealed` `match_arm` finding
with no `static_limit_kind` under `rust_caller_loop_selector_unresolved` when:

- the changed line is one integer-literal arm of a one-parameter owner whose
  body matches on that parameter;
- the owner's only call (no other function or test calls it) is in a `for VAR in A..B` or
  `A..=B` loop in the `next` of an `impl Iterator for TYPE`, where each bound
  is an integer literal or a uniquely defined `const`, the range holds at most
  64 selectors, the call is `owner(VAR)` once at the loop body's top level, no
  `continue`, `break`, `return` or `?` precedes it and `VAR` is not rebound;
- the arm's selector is in that range (the range and its file:line are
  recorded as `caller_loop_selector_domain` evidence);
- a non-ignored related test binds
  `let x = TYPE::ctor(..).collect()` directly and uses `x` only as a whole
  operand of `assert_eq!`, with the constructor defined once in the file and returning `Self` or the iterator type.

An arm outside the range, an unresolved, empty or oversized range, an
unreadable loop, a caller that is not `Iterator::next`, a second loop caller,
or a consumer that takes, filters, maps or mutates the items keeps the gap.
ripr does not prove the loop is entered for the test's input or that the arm's
value reaches the compared items, so nothing is credited: the corpus row
`regex-syntax-max-scalar-two-byte` moves from `gap` to `limited`, and
`regex-syntax-word-byte` stays a gap. Credit needs a producer that proves loop
entry and value flow; #5503 stays open for it.

### Framework oracles ripr does not evaluate

Six test idioms check a changed value through machinery ripr reads only at
the surface, and each used to leave a certain `weakly_exposed` claim.
`framework_oracle::withhold_framework_oracle_gap` withholds a
`weakly_exposed` or `reachable_unrevealed` finding with no
`static_limit_kind` under `rust_framework_oracle_unresolved` when a
non-ignored related test matches one of these shapes:

- **environment**: a `match_arm`, `predicate` or `error_path` probe, a
  `direct_owner_call` test with a strong assertion that calls
  `set_var("NAME", ..)` or `remove_var("NAME")`, and an owner body that calls
  `env::var("NAME")` or `env::var_os("NAME")` with the same literal name,
  with the owner called after the first such write. A different variable, a
  non-literal name, a write after the call or a relational-only test keeps the
  gap (`lib-serial-test-batch-default-relational`).
- **mock closure**: a test with a strong assertion and an `expect_<m>()` call
  whose `.returning(|..|)` closure uses one of its named (non-`_`) parameters,
  where the changed line calls `.<m>(`. A closure that ignores its arguments,
  or a changed line that does not call the mocked method (the grace predicate
  of `lib-mockall-grace-boundary-times`), keeps the gap.
- **expect-test**: a `direct_owner_call` test comparing a non-empty
  `expect![[..]]` literal with `.assert_debug_eq(..)`, where the asserted
  operand is a call to the owner or a local whose live binding where the
  assertion runs was made by `let [mut] x = ..owner(..)`. A later `let`
  (even on the same line, in a closure or callback body the assertion sits in,
  behind an attribute, or any binder of the same name whose scope holds the
  assertion: a nested `fn` parameter, a closure parameter, an `if let` / `while let` / let-chain / `for`
  pattern, a match-arm pattern or guard, a struct or tuple pattern), an
  assignment (destructuring, indexed place, one inside another `let`'s
  initializer, or a later one in the same statement such as `y = x = 5` or
  `foo(y = 2, x = 5)` included) or `&mut x` / `&raw mut x` / `addr_of_mut!(x)` borrow (any bracket), keywords read the same across
  newlines, tabs and comments, a
  binder inside the assertion's own arguments, a macro-brace `let`, a binding closed
  with its block, and a binding made only after the assertion do not reach it.
  A test that defines a `macro_rules!` or `macro` before the assertion, or
  hands the local to any macro other than the argument-reading standard and
  snapshot macros (an exact list: `assert`, `assert_eq`, `assert_ne`,
  `debug_assert*`, the insta `assert_*_snapshot` family, `format!`, `print*`,
  `matches!`, `vec!`, `dbg!`, `with_settings!`, .., spelled bare or rooted at
  `std`, `core`, `insta` or `expect_test`; any other path, a raw identifier or
  a user macro), gets no credit. Any `use` or `extern crate` item in the test
  body turns the allowlist off for that body (it can rename, glob-import or
  re-root a macro; an over-withhold). Whitespace or comments around `::` in a
  macro path are ignored, so `my ::dbg!(x)` is the qualified `my::dbg`: a macro defined
  elsewhere can bind or rewrite any name it is handed (an over-withhold). A bare allowlisted name shadowed by a module-level
  `macro_rules!` or `use` outside the test body is not detected (inherent
  residual). Residuals, kept as gaps: mutation
  through a method on a `let mut` binding (`x.push(..)`) is not tracked; the
  strict snapshot grader names the owner by its identifier, so a different
  receiver's `other.own(..)` or a shadowed `own` is read as the owner; aliasing
  and escape are not followed.
- **insta**: a `direct_owner_call` test whose snapshotted value (after an
  optional literal name) derives from the owner as above (a live binding at
  the assertion), on a changed `field:` initializer. With no inline `@`
  literal, an unredacted field is serialized into expected bytes ripr does
  not read and is withheld. A readable literal selector naming the field
  keeps the gap only when no unread settings can alter the comparison.
  Selector maps are parsed through Rust syntax, preserving Unicode trivia,
  raw strings, generic calls, closures and comment trivia. Unreadable maps,
  including nonliteral keys, establish neither serialization nor redaction.
  Executable whole names `add_redaction`, `with_settings` or `Settings`
  before the snapshot likewise identify unread configuration. After owner-result
  and changed-field gates, either uncertainty retains `static_unknown` with
  `rust_framework_oracle_unresolved` and accurate advice, including inline
  expected text. Settings after the assertion, strings/comments/longer names,
  another value's snapshot and unrelated changed lines do not supply this witness.
  Ordinary inline snapshots and literal redactions retain their existing
  disposition when configuration is readable. This is bounded syntax admission;
  settings scopes, type aliases and dynamic selectors remain unsupported.
  For shorthand initializers, the JSON snapshot reader checks the direct
  owner call, the exact field in its returned literal, the snapshot macro
  scope and the local field declaration. An omitted field or a visible
  hand-written serializer supplies no field witness. When the serializer
  cannot be established, the limitation names that uncertainty. A literal
  selector naming the field retains the existing gap.
  Snapshot-byte identity and positive projection credit remain with #8121.
  The same reader governs candidate field changes in
  repository seam evidence (#13278). The adapter supplies each extracted field
  expression while retaining owner-span checks, preserving field identity when
  initializers share a line or span several lines. On weak or unrevealed field seams, both
  full and compact producers read every directly related, nonignored test
  before detail caps, naming `rust_framework_oracle_unresolved` in the
  discrimination summary using the reserved `<code>: ` prefix. A test name or
  other source mention of the code cannot manufacture that marker. Raw class
  and all stage states stay intact. Pilot,
  agent brief and repair admission honor the marker, including when every
  stage is concrete. Literal redacted-field gaps and independent exact
  assertions keep their existing behavior. Return-value recommendations and
  other framework idioms are outside this repository-seam adaptation.
  The shared reader's bounded matching does not establish arbitrary callee
  identity: a separate direct owner call beside a snapshot initialized by a
  same-named method can still produce conservative uncertainty. That inherited
  false withholding remains an explicit residual under #8121.
- **fixture receiver** (#9609): a `return_value` probe whose changed line
  holds a closure (`|..|`, `move |..|` or `|| ..` opening an argument; a boolean or bitwise `||` / `|` is not one) in a `&self` method, and a `direct_owner_call` test
  with a strong assertion: an `assert_eq!` with a literal (number, string,
  `true`, `false`; a bare token, not an expression such as `1 + n`) on one side and `helper().owner(..)` on the other, or
  `x.owner(..)` for a `let [mut] x = helper();` earlier in the test. `helper`
  is a function of the test's file other than the owner. An inline struct
  literal receiver, a non-literal expectation and `assert_ne!` keep the
  finding. The withholding rule does not read arbitrary helper data.
  The bounded #9766 exception in `owner_pin/fixture_receiver.rs` credits
  `assert_eq!(fixture().total(), 42)` (either operand order, or one preceding
  immutable receiver binding) only when the owner's whole body is
  `self.field.iter().map(|(.., price, ..)| price).sum()`, returning `u32`.
  The actual tuple pattern has exactly one identifier and otherwise wildcards;
  rest patterns are not read. The receiver is an ordinary single-field record
  whose field is a standard `Vec` of tuples of `String` and `u32`, and the
  projected component is `u32`. A unique, unattributed zero-argument helper
  in the test's own file and module returns only that record literal, with a
  nonempty `vec!` of literal tuples (strings use literal `.to_string()`).
  Each numeric component must be literal. Attributes anywhere inside the
  vector data withhold credit: a cfg-pruned tuple cannot supply a live row or
  separate projected sums. The paired old expression must also
  be the same-field, same-arity `iter().map(tuple projection).sum()` pipeline,
  with a projected `u32` column. Unknown or other old pipelines (including
  product-to-sum changes) supply no new credit. Equal projected positions are
  equivalent binding rewrites and keep their existing reading, including
  single-row or zero-valued data; no all-mutants adequacy rule is inferred.
  Different projected columns are different functions: a row with 0 and 1
  separates them. Their checked `u32` sums over the actual literal fixture
  must differ. Equal aggregate totals (including cross-row cancellation) or
  overflow withhold the pin. This is an edit-specific activation check, not
  evaluation of arbitrary helpers or hypothetical alternative reductions.
  The indexed receiver method matching the owner must be unique after raw-name
  normalization; a competing by-value trait method can win dispatch over the
  inherent borrowed owner even when spelled with `r#`. Pipeline dispatch also fails closed
  for indexed receiver methods named `iter`, `map`, `sum` or `to_string`, an indexed
  `no_implicit_prelude` declaration, or imports, extern crates and item macro
  invocations (including trait/impl associated items) in the owner module
  or its same-file ancestors. Module and method raw identifiers use the same
  normalized identity. Helper construction also requires a closed scope in
  the owner's file; only exact `use super::*` from a helper directly inside
  the already-closed owner module is accepted. Other helper imports and
  item/associated macros remain unread. This can withhold
  unrelated imports or methods; general method resolution is not claimed.
  Declaration attributes come from the indexed declaration facts, not the
  function-body substring. The test has no parameters and contains only the eager
  assertion and its optional immutable fixture binding. Existing assertion
  execution, macro binding, receiver/type/import identity and plain-drop gates
  still apply. Only a pin credited through these gates can supply the
  corresponding returned-sum propagation fact and remove the resolved
  `fixture_opaque` stop reason. Computed or unresolved data,
  empty collections, extra helper statements, alternate exits, mutable or
  aliased receivers, rebound `vec!`, duplicate helpers, unrelated fields and
  nonliteral projected tuple components receive no new credit. General helper
  interpretation, other collection pipelines and recording doubles stay
  outside this exception. The corpus fixture-total row can read `credited`;
  its historical labeling observation remains unchanged.
- **recording double** (#9610): a `call_deletion` or `side_effect` probe
  whose changed line calls a method on a parameter typed `&mut dyn Trait`,
  and a `direct_owner_call` test that declares `let mut rec = Type { .. }`
  (an uppercase struct literal), passes `&mut rec` to the owner and, after the
  call, compares `rec.field` (a field, not a method call and not only its `.len()`, `.is_empty()` or `.count()`) in an `assert_eq!`.
  A concrete `&mut` parameter, a std collection, a constructor call, a method
  read or a comparison before the call keep the finding. The recorded value
  reaches the assertion through the double's own method. Outside the bounded
  recording rule below, ripr does not follow that method.

  **Bounded recording credit (#9766):** a same-file free owner sends one
  `String` argument through a local root trait. The asserted double has a
  unique same-file struct definition and trait implementation (possibly in an
  inline test module), whose method consists only of
  `self.field.push(argument);`; `field` is a standard `Vec<String>`.
  The test begins with its empty struct-literal double, an unqualified owner
  call, and an immediately following exact comparison of that field (or its
  standard `clone()`) to a nonempty vector of independent string literals.
  The equality has exactly two arguments, with an optional trailing comma
  followed by ordinary line or block comments.
  Diagnostic arguments refuse this bounded credit: they execute on comparison
  failure and may prevent the test harness from reporting that failure.
  The existing free-call binding authority must resolve the actual call to
  this owner; a module constant, static or constructor twin cannot borrow it.
  This supplies assertion-local observation, without changing reach or strength.

  Owner execution is bounded to primitive integer inputs, literal setup or an
  explicitly typed primitive slice `iter().sum()`, and direct sends. A scalar
  binding that shadows a slice removes that slice provenance. Raw parameter or
  setup binding names refuse credit. Declaration names in the recording file must
  be unescaped ASCII identifiers, so raw type shadows and Unicode normalization
  cannot borrow another declaration or retain aliased provenance.
  A later
  primitive comparison may guard further append-only sends. Format arguments
  are parsed out of their token tree: only primitive names or numeric literals
  and plain named/positional placeholders are admitted. Hidden calls, operators
  on unknown values, let-else, other setup/effects, type aliases, ambiguous imports,
  item expansion/attributes, and user-defined `clone`/`to_string` methods
  (including raw spellings) refuse
  this credit. A competing `push` declaration without the exact `&mut self`
  receiver also refuses credit: a borrowed trait method can run before the
  inherent vector mutation. A competing mutable-receiver method does not
  displace the inherent vector mutation. This guard does not broaden the
  existing refusal for an owner calling a push-named sink method.
  An inherent method on the target dyn trait with the sink method's name also
  refuses credit: Rust reports an ambiguous call, so the recorder's trait writer
  does not establish its binding. Raw trait references, qualified paths,
  parentheses, lifetimes and ordinary comments do not bypass this check.
  Other methods, other dyn traits and wrapper types retain their existing scope.
  Concrete mutable parameters, standard collection receivers,
  count-only observations, before-call assertions, no-op/constant writers and
  comparisons of another field retain their prior refusals. This rule grants
  no fixture-builder receiver credit.
- **local executor** (#9443): a `return_value` probe on an `async fn` owner,
  and a `direct_owner_call` test with a strong assertion: an `assert_eq!` with
  a literal on one side and `helper(owner(..))` on the other, where `helper`
  is a function of the test's own file other than the owner and the owner call
  is its only argument (a hand-written `block_on`). The owner's bare call is a
  future, so the compared value comes out of the helper, which ripr does not
  read. A sync owner, a helper defined elsewhere, a second argument and a
  non-literal expectation keep the finding. A helper that
  RIPR-SPEC-0197 verifies as a poll-to-completion loop over standard
  primitives (#9478) is read as `owner(..).await` and credits; every other
  single-argument local executor stays withheld, never credited.

Any one matching related test withholds the finding: a weaker sibling test
reads as evidence ripr gathered, not as the oracle that decides, and the
matching test is the strongest oracle ripr cannot evaluate. The shapes read
the test text, as code only: a write, binding or assertion that appears only
in a comment, a nested comment or a string (raw strings included) is not
there, while a real literal name or expectation is read from the original at
the same offsets. A macro that does not qualify is skipped, so a later one that
does still counts. Two limits are accepted: the mocked-method match reads the
method name, not the receiver, and only related tests (the first eight per
finding) are judged; either can withhold a gap, which only costs an advisory.

It runs after the should-panic rule and before `withhold_unsupported_gap`,
and writes the finding the same way. This withholding route credits nothing.
The isolated recording-double receipt (#10286) reads
`idiom-hand-mock-exact-line` as `credited`; `idiom-fixture-builder-total`
remains `limited` and `spec0231-oracle-events-sent-len-eq` remains `gap`.
This receipt does not measure the separately owned fixture-builder candidate
(#10297) or a combined tree.
Historical corpus effect before bounded recording credit (#9766):
`lib-serial-test-retries-default-arm`, `lib-mockall-recipient-predicate`,
`lib-expect-test-assert-debug-eq-variant-payload` and
`lib-insta-json-unredacted-sibling-field` move from `false_actionable` to
`abstained`, which their cases accept. `idiom-fixture-builder-total` (#9609)
and `idiom-hand-mock-exact-line` (#9610) move from `gap` to `limited`, which
their cases accept.

### Exact pins on shapes the owner pin does not read

An isolated test that calls the owner directly and pins its whole result with
a plain `assert_eq!` is a real oracle, but the owner-return pin (RIPR-SPEC-0197)
credits it only when the changed expression is a tail it can read. Three owner
shapes fall outside that reading, and each left a certain `weakly_exposed`
claim ("no assertion text references this probe's changed expression") on a
test that may notice the change (#9440):

- **closure tail**: a `return_value` probe (and, since #21258, the
  `call_deletion` or `side_effect` probe of the same line) whose changed line
  overlaps the owner's tail expression, where that tail holds a closure and nothing outside
  closures branches, loops, short-circuits or applies an argument only on some
  inputs. `Option` / `Result` combinators (`map`, `and_then`, `then`, ...) are
  such inputs; `map` and `filter` count as unconditional only on a receiver
  chain that reaches an iterator source (`iter`, `into_iter`, `chars`,
  `windows`, ..., or a range) through iterator adaptors alone, so
  `xs.iter().next().map(..)` stays an `Option` combinator. The changed line
  must overlap a closure of the tail. A spawned thread joined in the tail (except the
  whole-body, branch-free `std::thread::spawn(move || e).join().unwrap()` that
  RIPR-SPEC-0265 rule 4 credits), a returned closure
  the test applies, and an adaptor chain the owner or the test collects are
  this shape. The owner has no `return`, `?`, `break` or `continue` outside
  closures.
- **closure local** (#21258): a `return_value`, `call_deletion` or
  `side_effect` probe whose changed line is in a `let` without an `else`,
  where the initializer holds a closure under the closure-tail conditions, the
  owner's tail reads a name that `let` binds, and no later statement rebinds or
  assigns one of those names
  (`let (fst, at) = self.split_by(|x| ..); (fst, at.0)`).
- **returned tuple** (#21258): a `return_value` probe whose changed line is in
  the tuple the owner returns, where the tuple holds no closure and the owner
  has no other exit. Only the part-by-part pin below withholds it.
- **returned receiver**: a `call_deletion` or `side_effect` probe whose
  changed statement is a method call on `x`, in an owner whose tail is exactly
  `x` (`v.sort_by_key(..); v.truncate(2); v`). A `write!` or `writeln!` whose
  first operand is `x` or `&mut x` is the same effect (#20889), bare, under
  `.unwrap()` or `.expect(..)`, or bound to `_`
  (`write!(out, "{}", line.trim()).unwrap(); out`). One followed by `?` is
  not, because it may leave, and neither is one inside a branch.
- **let-else exit**: a `return_value` probe whose changed line is inside the
  `else` block of a `let ... else` (not its initializer), in an owner whose
  every other `return`, `?`, `break` or `continue` outside closures is inside
  an `else` block too.
- **propagated error** (#20932): an `error_path` or `return_value` probe whose
  changed line is in the arguments of `callee(..)?`, where `callee` is a free
  function and that `?` is the only one in the owner. The pin is an exact
  `assert_eq!` of the owner's whole call with an `Err(..)` whose variant the
  one indexed `callee` names and the owner does not. No other call in the owner
  may produce the error: not a second call of `callee` (`parse(a)?` before the
  changed `parse(b)?` can return first), not a workspace function that names
  the variant or returns a `Result`, and not a macro ripr does not know. ripr
  does not follow the changed arguments into that error. An edit beside the call
  (`Ok(check(x)? / 2)` to `Ok(check(x)? >> 1)`) runs only after a success, so
  the gap stays. An `Ok(..)` pin, an error the owner builds itself, and an empty or zero input keep the gap.

`pinned_shape::withhold_pinned_shape_gap` withholds a `weakly_exposed` finding
with no `static_limit_kind` under `rust_pinned_shape_unresolved` when the
shape holds, reach and infection read `yes` and propagation reads `yes` or
`weak`, the discriminator reads `(observation_unverified)`, and some related
`direct_owner_call` test (not `#[ignore]`, no `#[should_panic]`) has a strong
exact-value `assert_eq!` with one operand that is the owner's call itself
(`owner(..)`, applied again as `owner(..)(..)`, or consumed by `.collect()` /
`.unwrap()`, never a projection such as `.len()`, an operator or a wrapping
call) and the other not naming the owner. A call on an empty or zero input
(`[]`, `vec![]`, `""`, `None`, `::new()`, a bare `0`) is not such a pin: the
closure or exit may not run, so the gap stays. One matching test suffices.
For the two closure shapes and the returned tuple the pin may also go through a receiver or a `let`
(#21258). The call is `owner(..)`, `Path::owner(..)` or `local.owner(..)`, where
a top-level `let` earlier in the test builds the local from an input that is not
empty or zero. That `let` must also spell the owner's own type for a method
call (`let s: Set = ..`, `Set(..)`, `Set { .. }`, a `Set::new(..)` that returns
`Set`, `.collect::<Set>()`): another type's method of the same name is not a
pin. The call is either a whole operand, or the initializer of a top-level
`let` that binds one name or a tuple of names. Then every bound name must be,
whole, an operand of a later exact `assert_eq!`: the name itself (`at`, `*at`)
or a copy of all its elements in order (`before.to_vec()`,
`before.iter().copied().collect::<Vec<_>>()`). A dropped part (`_`), a part no
assertion reads, a part read only through a projection (`before.len()`), a name
that a statement other than an assertion uses before its check (`at = 2;`)
or a test that may leave early keeps the gap, because the change may show only
in the part the test does not check.
The rule runs after the framework-oracle rule and before
`withhold_unsupported_gap`, writes the finding the same way, and credits
nothing.

The slice-parameter adaptor tail of RIPR-SPEC-0265 is left to that spec's own
pin: it credits a non-empty literal input and keeps the gap for an empty one
(`trap-iter-empty-slice`, `grid-iter-property`), so this rule skips any owner
whose body that spec admits.

Decision (#9440, reversible): withhold rather than credit. Whether the pinned
input runs the changed closure or takes the `else` exit is a question ripr
does not answer here, so neither the gap nor credit is established. Crediting
the shapes whose closure the call runs on every input (a spawned and joined
closure, a returned closure the test applies, a `Result` collect) needs those
shapes added to the pin rules with runtime controls; that is follow-up work,
not part of this rule. RIPR-SPEC-0265 rule 4 has since taken the spawned and
joined closure whose body runs on every input. The cost is that a true gap in these shapes reads
`static_unknown` too: `shape-let-else-branch-unreached` and
`shape-windows-strict-vs-loose`, whose cases accept `limited`. The zero-input
rule keeps the gap for `shape-closure-returned-zero-input`.

Corpus effect on main: `shape-sort-direction-truncate` and
`shape-let-else-branch-pinned` move from
`false_actionable` to `abstained`; `shape-let-else-branch-unreached` and
`shape-windows-strict-vs-loose` move from `ideal` to `abstained`. The cases
`shape-closure-returned-adder`, `shape-collect-result-short-circuit` and
`shape-impl-trait-return-filter` (same rule, `false_actionable` to
`abstained`) and `shape-closure-returned-zero-input` (gap kept) are added by
#9463; their rows are blessed there. No other row moves.

### Methods the language calls implicitly (#9441)

A trait-impl method often runs with no call that names it: `Money(2) +
Money(3)` runs `Add::add`, the end of a block runs `Drop::drop`,
`Countdown(3).collect()` runs `Iterator::next`, and `shapes[0].area()` on a
`Vec<Box<dyn Shape>>` runs whichever `area` the box holds. Name-based reach
then finds only tests that share the owner's file or a name token, the reach
stage reads `weak` ("No test is seen calling `add`"), and the finding read
`weakly_exposed` although the test pins an exact value.
`implicit_call::withhold_implicit_call_gap` withholds a `weakly_exposed` or
`reachable_unrevealed` finding with no `static_limit_kind` and reach `weak`
under `rust_implicit_call_unresolved` when the owner is a trait-impl method and
a non-ignored indexed test with a strong assertion, read as code with
comments and strings masked, matches:

- **syntax trait**: the trait is an operator trait (`Add` .. `ShrAssign`,
  `Neg`, `Not`), `Drop`, `Iterator`, `IntoIterator`, `DoubleEndedIterator`,
  `ExactSizeIterator`, `Deref`, `DerefMut`, `Index`, `IndexMut` or
  `PartialOrd`, the test names the impl's self type as a whole identifier,
  and its code spells that syntax. An operator, index or ordering trait calls
  the method on its `Self` operand: the left operand of a binary or assigning
  operator (`+`, `-`, `*`, `/`, `%`, `&`, `|`, `^`, `<<`, `>>`, `<`, `>`
  including `<=` and `>=`, and the `=` forms), the base of `[`, the operand
  after a unary `-` or `!`. A `-` that is `->` or `-=`, a doubled `&&`/`||`,
  a closure parameter list and a macro bang are not operators. `PartialOrd`
  is also reached through `partial_cmp`, `max`, `min`, `sort` and `clamp`.
  For the withholding gate (not the relation rule below), `Drop` needs `drop(`
  or an inner block; the iterator traits need an
  iterating `for`, any method call (a terminal adapter such as `any`, `len` or
  `next_back` consumes the value) or a path call into an iterator trait; `Deref` has no
  syntax to inspect. A workspace declaration of a trait with an operator
  trait's name is a different trait the operator cannot call, so the gap
  stays;
- **dispatch**: any other trait except those the gated std rules own
  (`Display`, `Debug`, `PartialEq`, `Eq`, `Ord`, `Hash`, `Clone`, `Default`,
  `FromStr`, `Serialize`, `Deserialize`, `Visitor`, `Arbitrary`, `Error`), the
  test names the self type, it calls `.<method>(` on a receiver, the method
  takes `self` (an associated function is called by path, never on a
  receiver), and the trait is declared once with one impl of the method for
  that type. A test-local shadow trait or second impl makes `Sample.render()`
  run the shadow, a real gap (`rust_trait_impl_shadow`,
  `rust_trait_parent_shadow`).

The pass asks the fail-closed question: is the test's use of the syntax
*provably unrelated* to the impl (#9540)? Naming the type beside an unrelated
use does not run the method, so these keep the gap:

- the `Self` operand is positively not the impl's type: a numeric or boolean
  literal (`assert_eq!(1 + 2, 3)` beside an unused `Money(0)`), or an
  identifier whose `let` has a type annotation or a constructor or
  struct-literal initializer (`Tile(1)`, `Tile { .. }`) naming another type.
  A path call such as `Factory::new()` or a helper `money(2)` stays unknown,
  and a literal is not another type when `Self` is a primitive;
- the result is thrown away: `let _ = a + b;`, or a `let` whose name nothing
  reads again, beside an unrelated assertion;
- a dispatch call whose receiver is a binding of another type
  (`let tile = Tile(3); tile.area()`), or whose result is thrown away.

An operand ripr cannot type (a helper's return value, an associated constant,
a field, a destructured tuple, a name with no `let`, a name bound more than
once by a shadowing `let`, `for`, closure parameter or match arm, an operand
that a tighter operator or a postfix `.`, `?` or `[` takes first, as in
`Money(2) * 3 + a` or `-t[0]`) might be the impl's, so the withholding stands: a wrong actionable signal is worse than a missed
advisory. A reassignment (`acc = acc + x`), a destructuring `let` (`let Money(v) = ..`),
a compound assignment or `IndexMut` write (it changes its operand even when
the unit result is discarded) and an assertion statement count as using the
result; statements nest braces, so a
struct literal or closure body does not end one.

A test with no strong assertion (`negation_is_only_exercised`,
`assert!(a < b)`), a test that never names the self type, a dispatch test that never calls the
method name, an ignored test, and a finding whose reach is not `weak` keep
their class: the rule only withholds, so the actionability flip stays
fail-closed. Corpus effect: `shape-drop-impl-side-effect` and
`shape-dyn-trait-method-exact` move from `false_actionable` to `abstained`,
which their cases accept. `shape-dyn-trait-method-twin-input` is a true gap
(`partially_discriminated`: the input cannot tell the twin impls apart) that
now reads `abstained` instead of `ideal`; its case accepts `limited`, and ripr
cannot tell twin impls apart from a dyn call, so the rule trades that one
advisory for removing three false actionable claims. The finding names at most
three judged tests.

#### Values a function returns (#22116)

A test rarely names an iterator or guard type. `start.iter_days().rev()` runs
`Days::next_back`, and `{ let _held = pool.lock(); }` runs `Held::drop`, but
`Days` and `Held` appear only in the declared return types. For an owner in an
impl of `Iterator`, `DoubleEndedIterator`, `ExactSizeIterator` or `Drop`,
`implicit_call::returned_value` therefore accepts a test that never names the
type when all of these are read from syntax:

- a call in the test runs a workspace function declared to return the impl's
  type, or an `Option` or `Result` of it that the test unwraps. The function is
  an inherent or trait method whose receiver is typed from a constructor, a
  literal or an annotated local; an associated function (`Clock::day()`); a
  free function; or a method of a trait that extends `Iterator`. Every
  workspace function the call could mean must return the type;
- the value, followed through the test's own `let`, the standard lazy adapters
  and up to two helper calls (fewer when it passes through many `let`s), is
  used in a way that may run the owner: a draw from the back for `next_back`, a
  `skip` for `nth`, `.size_hint()` (or `.len()` when the type has no `len` of
  its own) for `size_hint`. For `drop`, every use must be a plain `let`, a
  statement, a method call, a field read or a `for`, and none may move the
  value into a function other than `drop`, into a method that takes `self`, or
  through `into`;
- nothing that syntax shows may keep the call or the use from running: a
  branch, the right side of `&&` or `||`, a `match` arm, a `let .. else` block,
  the body of a loop whose items are not written out in the test (or stand in a
  `mut` binding), a closure other than one passed to `catch_unwind`, a macro
  that is not a standard one, the message of an assertion, an `async` block, a
  `cfg`, a function inside the test, or an earlier `return`, `break` or
  `continue`;
- an exact assertion holds the call or stands below its statement. For `drop`
  it stands below the end of the value's scope.

The rule withholds and never credits: whether the assertion depends on the
changed line is what stays unknown. A changed condition stays a gap, because
running a comparison does not show that a test would notice a moved boundary.
The gap also stays when the test, its file, the method or its impl stands under
a `cfg` other than `test`, `not(miri)` or `any(test, ..)`, when the test's
inline module does and the default features do not turn that on, or when the
method's body holds a `#[cfg(..)]`; when the test is `#[should_panic]` or some
builds ignore it (`cfg_attr(windows, ignore)`); when the type name is declared
twice, imported from another crate or implemented for different type arguments
(`Cursor<Fwd>` beside `Cursor<Bwd>`); when a method that an iterator extension
trait adds shares its name with one of the standard collections; when the type
overrides the method that runs instead (`fold` under `sum`, `collect` or
`extend`, `rfold` for the same from the back, `nth` under `skip`) or an adapter
the test calls; and when nothing can be drawn (`take(0)`, the far end of a
`chain` that is not drawn to its end). A finding that already reads
`rust_transitive_reach_unresolved`, because ripr could not follow a caller,
takes this limit instead when a test gets the value this way.

Known limits, where the rule may withhold a real gap: a condition or `cfg!`
inside the owner that the test's input or build never meets; a length or range
that is empty only at run time or through an expression (`take(1 - 1)`,
`0..=LOW`), or because a `skip` passes the last item; the far end of a `chain`
collected into a `Result` or `Option` that stops before it; a function a macro
generates under the same name; a feature set on the `mod name;` line of a file,
on a module around the method, or by a `cfg_attr` in its body; an `async`
function whose future is never awaited; a test that ends early through a macro
of its own or `process::exit`; an assertion that stands below the call but
above the use; a type with its own `nth`, `nth_back` or `fold` under adapters
that choose between them and `next` (`step_by(2).find(..)`,
`skip(2).take(5).count()`); a second impl for `&T`; a type that a `use
other::*` or a `path` dependency brings from outside the repository; a value
replaced through `std::mem::replace` or whose receiver was given another value;
and a collection of the workspace that ignores the items it is given.

It may also keep a gap for a line that a test does run: when a `take` or `zip`
after a `chain` does reach its far end, when a `Vec` is collected from a type
with its own `fold` or `rfold`, when the type has its own `nth` and an adapter
that draws items one by one asks for it, and under a `cfg` such as `unix` that
this host meets.

Measured by editing changed lines of published crates and running their own
tests. On 12 crates used while writing the rule, it moves 39 lines with a known
answer: tests notice an edit of 37, and run 2 without noticing it. On 25 other
crates it moves 27 lines, all in five crates, and 25 have an answer. Tests run
24: an edit of 17 is noticed and of 1 is not, and for 6 only a panic was tried.
No test runs the last one.

### Owners reached without a call ripr can place (#9442, #9443)

A gap pairs an assertion with a call to the owner. Four source forms give
ripr no such call although the test's oracle is real, and each used to read
`weakly_exposed`. `indirect_owner::withhold_indirect_owner_gap` withholds a
`weakly_exposed` or `reachable_unrevealed` finding with no `static_limit_kind`
under `rust_indirect_owner_call_unresolved`:

- **function value**: a non-ignored test with an assertion, in the owner's file
  or an integration test, names the owner without calling it: an argument
  (`.map(inc)`) or an untyped binding that is passed on (`let f = inc; rows.map(f)`;
  one that is only called is the owner's own call under RIPR-SPEC-0197, and a typed `fn` pointer binding is left to RIPR-SPEC-0115).
  A bounded `.map(owner)` chain that the owner pin credits (RIPR-SPEC-0197,
  #9478 slice A) is `exposed` before this limit is consulted; a refused chain
  that still names the owner as a value (async or method owners, non-matching or
  non-literal expectations, a change invisible at every input) keeps this
  limit. A chain whose path is unresolved, shadowed by a local binding, or
  qualified to a different same-leaf function is not a value use of the owner and
  is decided by the ordinary classification rules. A call
  `inc(..)`, a macro `inc!`, a method `.inc`, a `use` declaration, a field label
  `inc:`, a `fn inc` definition and a test that binds a local or parameter
  named `inc` are not value uses. A mention only in production code keeps the
  gap, since no test is shown to run it. Item declarations are not value
  mentions, including multiline imports. A nested `fn` or an import of
  another item only shadows bare references within its lexical block; an
  owner-qualified value (including a raw identifier) remains a mention. A
  nested module does not inherit the enclosing block's item shadows. Grouped
  imports retain their full
  paths, and an inner owner-preserving import overrides an outer shadow.
  References after a declaration on the same line remain visible. Opaque,
  conditional and glob bindings do not establish another owner. Imports suppress
  a bare mention only when the shared call-identity resolver establishes a
  different same-name definition; unresolved reexports and aliases retain the
  limit. A test body the shared parser refuses proves no declaration range, so
  a single-line `use` mention keeps its lexical exclusion there and the body's
  remaining declarations stay unproven. The body of a `macro_rules!` definition
  is token text, not a mention: it is inert only when the macro has no
  `#[macro_export]` and its name occurs as no identifier token (comments and
  strings counted) outside its own definition, so an unused macro cannot
  withhold the gap (#12231). Any other occurrence, including a forwarded
  `forward!(name)` that expands `$m!()` and a comment-separated `name/**/!()`,
  keeps the limit, as does any scan containing `include!` or a `#[path]` module,
  whose unseen text may invoke the macro. This is not general name resolution or
  macro expansion (#10162).
- **blanket impl hop** (#6732): the owner is a trait-impl method
  (`impl Render for f64 { fn render .. }`), and a related test that never
  spells the owner's name calls a blanket entry (`impl<T: Render> ToText for
  T`, also `&T`) whose body calls the owner on `self`, on a receiver that
  resolves to the owner's `Self`. Reach is established, but the owner pin
  does not read a trait-impl owner behind such an entry, so the finding is
  limited rather than left as a weak gap. The hop is reach only when the
  bound is the owner's trait spelled as one bare name, the owner impl, the
  blanket entry and that trait's only declaration share one module (so the
  bare name cannot be an import of another crate's trait), no second trait
  of either name is declared or named by another impl, and no function other
  than the entry and its trait's own declaration shares the entry method's
  name (a concrete `impl ToText for f64` is what Rust runs, and an unrelated
  trait's method matches the same spelling). Symbol ids carry no fn-body
  scope and a macro-generated impl is not indexed, so a trait declared inside
  a function body or a generated concrete impl is a known reading limit; it
  can only withhold a gap, never credit one. A
  module-qualified or differently parameterised bound, a generic free helper
  (`fn text_of<T: Render>(x: &T)`) and a call on another receiver type are not
  the hop and keep the ordinary reading. A blanket test is judged even beside
  a test that calls the owner by name: that direct assertion can be weak while
  the blanket test discriminates, so it cannot establish a gap for the
  combined test set; a direct-only test set keeps its gap.
- **generated owner**: the changed line lies in no function of its file and the
  changed expression is an item-position macro invocation
  (`def_add!(add_five, 2 + 3);`). No function fact covers the invocation, so a
  related test's assertion cannot be paired with the changed value. When both
  the new invocation and the old one (the probe's `before` text read against
  the same definition) fit the bounded expansion below, ripr reads the
  function the macro defines. A one-line edit of that invocation is then
  classified through the generated function (RIPR-SPEC-0197, "Generated
  owners"), and an assertion that pins its return credits it before this
  limit is consulted. Every other case stays withheld under the same limit,
  and the advice says ripr read the generated function (#9478).
- **executor-wrapped call**: the owner is an `async fn`, and a related
  `direct_owner_call` test passes the owner call as the only argument of
  `block_on(..)`, written as a path (`futures::executor::block_on`) or as a
  method (`rt.block_on(..)`), or of a helper in the test's file whose
  signature mentions `Future`. A synchronous owner (its bare call is its
  value, whatever the helper returns), a second argument, or a same-file
  helper that does not take a `Future` keeps the gap; a literal expectation
  through a same-file helper is also read by the local-executor rule. The
  assertion reads the helper's result, and only a helper RIPR-SPEC-0197
  verifies as a poll-to-completion loop is followed to the future's output
  (#9478); every other helper leaves the finding limited rather than credited.

#### Bounded expansion of a same-file owner macro (#9478)

`syntax::generated_owner_macros` expands exactly one shape and refuses every
other, so an unread definition never becomes a function fact:

- the invocation is at item position, on one line, has no attribute and names
  the macro by a plain identifier; an invocation inside another macro's tokens
  is not an item and is never read;
- the definition is the only `macro_rules!` (or `macro`) of that name in the
  file, no `use` in the file imports the name, and it sits directly in the
  file or an inline module, before the invocation and in a scope that encloses
  it. Neither it nor an enclosing item carries an attribute that could drop or
  rewrite it; `#[macro_export]` refuses too, since an exported macro can be
  invoked elsewhere with other arguments;
- the definition has exactly one arm, a matcher of comma-separated
  `$name:fragment` metavariables, and a transcriber with no repetition
  `$( .. )`, no `$crate`, no comment and no macro call;
- every argument fits its fragment as ripr reads it (`ident`, `literal`,
  `expr`, single-token `tt`, `block`), with no trailing comma and no macro call
  or comment in the arguments;
- the substituted text parses cleanly as exactly one `fn` item with no
  attribute, a body and a declared return type.

The expansion is rendered on one line, so `facts::macro_generated_owners` can
pin the resulting function fact (its calls, returns and literals included) to
the invocation line. The fact is never registered in the index: probe
ownership, call identity, item nesting and rival-definition readers keep
seeing no function at the invocation, which is the fail-closed reading. Only a
caller that asks for the generated owner of one changed line gets it, with its
macro name. The one such caller that can credit is the generated-owner
classification in RIPR-SPEC-0197.

These forms are limited, not credited: crediting an unresolved iterator path,
an executor's return evaluated without a verified poll loop, or a macro-generated
owner outside the bounded expansion still needs evidence ripr does not have,
and a wrong credit is worse than an honest unknown. Both `credited` and
`limited` satisfy the corpus rows `shape-hostile-owner-through-fn-pointer` and
`shape-async-fn-block-on`; bounded `.map(owner)` with a resolved path and
literal expectation satisfies `shape-hostile-owner-as-path-value` as
`credited`, and the pinned generated owner satisfies
`shape-hostile-macro-defined-owner` as `credited`.

Two reading defects behind a neighbouring row are fixed instead of limited:

- `#[cfg_attr(<predicate>, test)]` introduces the built-in `#[test]` when the
  shared evaluator reads the predicate as true in a test build (`all()`,
  `test`) and `test` is the only attribute introduced:
  `cfg_predicates::attribute_introduces_only_test` for the fact normalizer,
  the parser and the owner pin. A sibling such as `ignore` or `should_panic`
  introduced beside `test` is not read as a test at all, because the readers
  of a test's attributes (`is_ignored`, `expects_owner_panic`) see only the
  literal attribute and would count a test a default run skips or inverts as
  a discriminator. A feature, target or custom predicate stays unknown and
  does not make the function a test. `shape-hostile-cfg-attr-test` is
  credited; `trap-cfg-attr-test-beside-ignore` and
  `trap-cfg-attr-test-beside-should-panic` are not.
- A comment after the owner's tail (`x + 1 // assert_eq!(f(1), 3);`) is not
  part of the tail: the owner pin compares the tail with comments masked on
  both sides.

### Crediting operator syntax (#9567)

Withholding is the fallback. When the test's operator provably runs the changed
impl, `related_tests::operator_dispatch` relates the test to the owner by
`direct_owner_call`, the same signal an `assert_eq!` over a user `PartialEq`
carries (#8999), so the reach stage is no longer `weak` and the implicit-call
rule has nothing to withhold. The finding is then judged by the ordinary
oracle pipeline: relating the test raises no class by itself.

The reading is as narrow as the equality one and fails closed. All of these
hold, or the test is not related and the abstention above applies:

- the owner is the method of a non-generic `impl <OpTrait> for T` with a plain
  self type, `OpTrait` is one of `Add`, `Sub`, `Mul`, `Div`, `Rem`, `BitAnd`,
  `BitOr`, `BitXor`, `Shl`, `Shr`, their `*Assign` forms, `Neg` or `Not`, and
  its method name is the trait's;
- the trait name is the standard one: no workspace file declares a trait of
  that name and the owner's file imports none by a non-standard path or glob;
- it is the only impl of that method for `T`, because `impl Add<i64> for T`
  beside `impl Add<T> for T` is chosen by the right-hand side, which ripr
  does not type, and neither the owner's file nor any workspace file defines
  a `macro_rules!` that expands to an `impl`, whose invocation could add an
  impl the index never sees;
- the test is in the owner's file, outside property-test macros, and no scope
  between the test and the file declares or renames another `T`;
- the `Self` operand is a whole operand whose type is syntactically `T`: a
  constructor `T(..)`/`T { .. }`, a unit struct, an associated function whose
  declared return is `Self`, or a `let` annotated `: T` or built by one of
  those, bound once. A reference (`&a + &b` runs the impl for `&T`), a method
  chain, a field, a call result, the tail of a longer expression (`a * b + c`)
  and an operand after a comparison or a block (`T { .. } - n` is a
  subtraction, not `-n`) are not resolved;
- the operand is not also a parameter, closure parameter or pattern binding
  elsewhere in the body, and a `>>`/`<<` (only those) is not inside an
  unclosed `<` of its statement (generic arguments), so a comparison earlier
  in the statement does not hide a `+`;
- the result is used: `let _ = a + b;` or a `let` nothing reads again does not
  reach an assertion.

A standalone compound-assignment statement (`let mut total = Money(1);
total += Money(2); assert_eq!(total, Money(3));`) qualifies for an
`AddAssign::add_assign` relation even though the operator returns unit. The
same-file, typed-`Self` and unique-impl gates still apply: integer `+=` beside
an unused `Money` and a second `AddAssign<i64> for Money` do not qualify, and
`+=` does not relate an `Add::add` owner. This is call-relation evidence;
whether the assertion discriminates the changed behavior is judged separately.

A closing `}` is a possible binary left-operand boundary for the shared
operator scanner. The later whole-operand/type check distinguishes
`let r = Money { 0: 5 } - n;` (a typed `Sub` operand, never unary `Neg`)
from `if true {} -n;`, `{} -n;` and `match true { true => (), false => () }
-n;`. Rust executes unary negation in those statement forms, but the bounded
reader conservatively relates neither `Neg` nor `Sub` there. An observed
separate expression (`let r = -n; assert_eq!(r, Money(-2));`) remains supported.

`operator_call_credit::block_statements_followed_by_minus_stay_unrelated`
and `operator_call_credit::standalone_add_assign_keeps_typed_operand_and_unique_impl_gates`
pin these boundaries (#9813).

A relation says the operator runs the owner, not that an assertion would
notice the owner change. When no assertion shares a token with the changed
expression (a result built through `Self(..)` or `Self { .. }` asserted
against `Money(..)` operands, a destructured result), reveal reads the
observation as unconfirmed and the finding would read `weakly_exposed`, a "add
a test" signal for code the test pins. `withhold_implicit_call_gap` therefore
also applies to a finding whose reach is established, when every test related
by a direct call reaches the owner only through syntax (none calls the
method as `.name(`, matched to the related test by name, file and line) and the
finding is `weakly_exposed` or `reachable_unrevealed` with infection read
and propagation read or weak, so only the discriminator is unconfirmed (stage
states decide this, with the same infection and propagation test as
`withhold_pinned_shape_gap`, which also requires the summary token this rule
does not; the discriminate summary
differs between "an assertion matched but cannot confirm" and "no assertion
matched", and both leave the credit unconfirmed): it stays `static_unknown`
under `rust_implicit_call_unresolved`. A finding whose infection or propagation
is not read, such as a changed line behind a branch the test never takes,
keeps its class. A call that names the owner decides reach itself and is
judged by its own evidence: `.name(`, `<Money as Trait>::name(` where the
qualifier is exactly the impl type and `Trait` is the owner's trait, spelled bare
or under `std::ops`/`core::ops` and implemented once for the type (`Add<f64>`
beside `Add<Money>` is ambiguous; spelled trait arguments, as in
`<Money as Add<Money>>::name(`, must equal the impl header's, with an omitted
right-hand side read as the self type), or
`Money::name(` when the type has no other method of that name (an inherent
`name` wins the path, and a second trait's `name` makes it ambiguous). Another
type's `name`, another trait's, a type that only ends in the impl type, a
longer method name, text inside `stringify!` (never evaluated), and a
module-qualified path (`crate::Money::name(`, which may name another module's
`Money`) do not count and leave the test syntax-only, as does a test body that
brings its own `Money` in by `use` or declares one (`type`, `struct`, `enum`,
`trait`, `union`). A same-file path call can lift withholding only when the
test's enclosing scopes leave the type and trait bindings clear. A foreign
named import, local alias, local module or macro invocation in those scopes
refuses the lift, because an invocation's expansion can introduce a binding
without naming it at the invocation site; unrelated sibling modules do not. A direct
`super::Money` import from the owner's module is admitted, including the
grouped `super::Money::{self}` spelling. A grouped `other::Money::{self}`
binds the foreign `Money` and refuses the lift. Other same-name imports,
foreign globs, cross-file calls, unparsed or ambiguous scopes are withheld
when their identity cannot be established. Inside the owner's own module a `struct`, `enum` or `union` of the type name is the
definition and is admitted only when the impl header spells its self type as a
bare name; with a qualified header (`impl Add for other::Money`) a same-module
`type Money = ..` or other rebinding refuses the lift. A local alias to the owner still
fails closed at the relation stage. The test must also reach this impl directly
to be judged this way. Related rows are capped for display, but this decision
reads the admitted direct rows before that cap. A named call outside the display
window, or in a test with more than eight assertion rows, can therefore lift the
syntax-only withholding. For capped findings, a `.name(` call lifts the
withholding only when the bounded receiver and scope checks tie that call to the
owner; a foreign or unresolved receiver does not. The existing uncapped method
reading is unchanged. A capped operator-only relation still stays withheld,
and an ignored named test does not lift that withholding. The call only lifts the withholding: the finding is then
classified from its own stages, and an assertion-free path call leaves it an
unconfirmed `weakly_exposed` rather than borrowing evidence.
A confirmed
credit (`Money(other.0 + self.0)` against `Money(2) + Money(3)`) is untouched
and reads `exposed`.

`a[i]` credits the same way (#10552). A read runs `Index::index` and a write
(`a[i] = v`, `a[i] += v`, `&mut a[i]`) runs `IndexMut::index_mut`, so a site is
credited to the one impl it runs. The receiver is a whole operand typed as the
impl's self type (a leading `&` or `&mut` is allowed because indexing
auto-dereferences; a field, method chain or helper return is not), a read whose
value is discarded runs nothing a test can observe, and a site whose result is
projected further (`a[i].len()`, `a[i].x`, `a[i][j]`) is credited to neither
trait because the projection may borrow either way. A second `Index` impl for
the type (`Index<&str>` beside `Index<usize>`) leaves every site unattributed,
as for operators. An unconfirmed credit stays withheld; an assertion-free test
stays a real `weakly_exposed` gap.

`Iterator::next` is related the same narrow way (#10553); the relation alone
credits nothing. A test relates to `next` only when a `for` loop or a consuming
adaptor (`collect`, `sum`, `product`, `count`, `last`, `fold`, `reduce`,
`for_each`, `any`, `all`, `find`, `position`, `nth`) drives an owned value of
the impl's type. A lazy adaptor, an inherent method of the same name, an
adaptor the iterator impl itself overrides (`fn count(self)` inside
`impl Iterator`), a redeclared type, or a macro that may add an impl relates
nothing, and so does a site that may never run: one not at the test body's top
level (a closure, a nested `fn`, a branch or a loop body), a brace-less
closure, or a statement disabled by an attribute such as `#[cfg(any())]`. An
earlier `return`, `?` or `panic!` is not tracked, as for operators. A related
test with an exact assertion leaves the finding `static_unknown` unless the
sibling-effect oracle confirms that the assertion reads a cell the iterator
writes (`Counter { sink: state.clone() }` then `assert_eq!(state.get(), 1)`),
which credits it. A collected or returned value has no such carrier yet.

`Drop::drop` is related when a test drops a value at scope end (#10553). A
statement-position `{ .. }` block that binds an owned value of the impl's type
in a `let` and uses the name only as a method or field receiver, or `drop(x)`,
`mem::drop(x)` of such a value, runs `drop` before a later assertion. The
relation refuses a value that is moved, leaked (`mem::forget`, `ManuallyDrop`,
`Box::leak`, anywhere a file naming the type spells it), or reached through a
by-value method of the type or any std method the index cannot see; a `drop` or
`mem` the test file may rebind (a local `fn drop`, `mod mem`, a renamed or
foreign `use`, a `mem` imported from another file, a local binding named `drop`); a reference operand; an assertion that came before the drop; a
value that lives to the end of the test (it is dropped after every assertion);
and the sites an iterator relation refuses (closures, branches, `#[cfg]`-disabled
statements), including a guard bound inside a branch or closure of the block.

Unlike `next`, a destructor is not credited by the ordinary sibling-effect read. A
guard's counter shares no token with the changed line, and relating a scope end
lifts reach, so without a gate the ordinary oracle credited an assertion on a
different cell, a fresh guard cell, a cell the test re-created or wrote itself,
or an assertion that ran before the scope (#9567). Only an assertion-local
scope-end carrier ties an assertion to the end of a scope (#10814): the related
test creates one local shared handle (`Rc::new(Cell::new(n))`, or an empty
`Rc<RefCell<Vec<_>>>`), builds one record-literal guard of the impl's type
whose field is `handle.clone()` (every other field a literal), ends the guard's
scope with a top-level `{ let g = Guard { .. }; }` block or a top-level
`drop(g);` of the standard function, and then asserts, at the top level and
after the scope, on a wrapper of that same handle whose expected value is
exactly what the destructor's changed write stores. The handle's initial state
must differ from the stored one, and no other top-level statement may mention
the handle or the guard. The impl is the type's only `Drop` impl in the
workspace, no alias, `use` or item macro names the type or could add an impl,
the test carries no attribute but `#[test]`, and no earlier top-level statement
can end the test (`return`, `?`, `break`, `continue`, `yield`, or an `exit` or `abort` call). The initial and stored states are compared as numbers, a raw identifier counts as a mention, and an attribute on the scope block refuses it. Reading the
destructor's write requires the changed line to be a `side_effect` or
`call_deletion` write of one self field. Such a finding is credited like an
iterator's, and a destructor finding stays `exposed` only when every strong
contributing test is carrier-confirmed.

Every other shape stays `static_unknown` (`rust_implicit_call_unresolved`): an
assertion on another cell, a guard that writes a fresh cell, a handle the test
re-creates, aliases or writes after the scope, an assertion before the scope, a
guard that lives to the end of the test, is moved, leaked, held in a closure or
scoped in a branch, a shadowed `drop`, a second `Drop` impl for the type name,
an alias or `macro_rules!` in the file, a `#[should_panic]` test, and an early
`return` before the scope (#10805 tracks the relation itself). An assertion-free
test stays a real `weakly_exposed` gap. The same gate covers every probe family:
an `exposed` verdict on a standard `Drop::drop` the carrier does not confirm (a
predicate on the changed line, a name match on the free `drop`) is rewritten to
`static_unknown`. A local trait named `Drop` is an ordinary trait and is not
gated.

Corpus effect: `shape-op-add-impl` moves from `limited` to `credited`, its
ideal verdict.

### `FromStr::from_str` through `str::parse` (#5334)

`"1.2".parse::<Version>()` runs `from_str` of `impl FromStr for Version`
without naming it. `related_tests::parse_dispatch` relates such a test to the
owner by `direct_owner_call`, so the turbofish spelling reads exactly as the
same test written `Version::from_str("1.2")`; the finding is then judged by the
ordinary oracle pipeline. The reading follows the operator one and fails
closed. All of these hold, or the test is not related:

- the owner is `from_str` of a non-generic `impl FromStr for T` with a plain
  self type (`FromStr` spelled bare or under `str::`, `std::str::` or
  `core::str::`), the trait name is the standard one (no workspace file
  declares a trait `FromStr` and the owner's file imports none by a
  non-standard path or glob), and it is the only indexed `FromStr` impl for `T`;
- the test is in the owner's file, outside property-test macros and
  `stringify!`, no scope between the test and the file declares or renames
  another `T` or `str`, the owner's file defines no `macro_rules!`, and no
  workspace `macro_rules!` expands to an `impl` the index never sees; or the
  test is in a plain integration-test file of the owner's package, `T` is a
  plain `pub` data type at the top of the library root declared once in the
  workspace, the owner impl and the `mod` chain to it carry no `cfg`, and the
  test file imports exactly `use <lib>::T;`, declares nothing named `T`, `str`
  or `<lib>`, holds no `extern crate`, `macro_rules!` or item macro, and the
  test (or helper) body runs only standard expression macros;
- the call is `.parse::<T>()` with the bare type name as its only generic
  argument and no arguments, in the test body or in a same-file assertion
  helper the test calls (one the helper credit lends);
- its receiver is a whole plain or raw string literal, or an identifier the
  enclosing function binds exactly once as a `&str` parameter, a `let`
  annotated `&str`, or a `let` of a string literal. Each is a `&str`, whose
  inherent `parse` wins over any trait method of that name, so the call is
  `str::parse`. A byte or C string (`b".."`, `br".."`, `c".."`) is no `&str`,
  and a user trait may give it a `parse` method, so it is refused. A `String`
  or any other receiver is refused.

A whole-literal receiver in the body of a test in the owner's file was related
before the other receivers and places above, and its assertions are read as
before: the rules below never withhold from it.

Any other test related this way never spells `from_str`, so the name-based
readings cannot tell which assertion holds the result. Such a test's assertion confirms
the change, and counts above weak, only when one compared operand is the parse
result itself (possibly unwrapped, expected to fail, converted with
`to_string`, or projected to a field; a local bound once to it; or under
`assert!` also `matches!`, `is_ok`, `is_err`), its receiver's value is spelled
in the source (a literal, or a non-`mut` binding or helper parameter a literal
fills),
and the other operand is shown to be parse-free. That rule fails closed. A
parse-free value is a literal, or one of the following over parse-free parts:
parentheses, a cast, a unary or binary operator, a block holding only its tail;
a tuple, array, record, `vec!` or `format!` (no captured name) in a test file
that defines no macro of that name; field access, or indexing by a literal; a
tuple-struct or variant constructor (by its upper-case name, with no workspace
function so named); an associated function of a type path (upper-case or
primitive) or a method, neither spelled `parse`, `from_str`, `leak` or `*_mut`
nor named like a `fn` of the test file (for an associated function also a
`const` or `static`), the associated function not on a cell, lock or atomic
type. A name is parse-free when it is an upper-case or qualified upper-case
path that is no local binding (and no `static` of the test file), or a
non-`mut` binding made once by `let` (tuple patterns included) or by `for` over
an array literal, or a helper parameter that every call in the test body fills
with a parse-free value, the helper named there only to be called directly. A
helper may rebind its parameter once by `let` from a parse-free value. A `&mut`
borrow or `&mut` type is never parse-free. Any other operand (a free-function
call, another macro, a closure or match binding, a `mut`, rebound, shadowed or
deferred local) keeps the admission off.

The other operand is also refused when it calls a method or associated function
on the parsed input (the same string literal, local or parameter), since that
can be the same parse (`Size::from("7")`, `"7".into()`); constructors,
`String::from` and the `std` text methods of `str` are not such calls. When the
changed line names the impl's workspace-declared error type, the other operand
is refused if it names that type only in a type argument or in the base of a
field or index projection (`Ok::<_, Error>(..)`, `(3, Error::Empty).0`), never
in a compared value. A variant imported bare is not seen. Any other assertion reads
`observation_unconfirmed`. One limit is shared with the direct call: a `static`
or `const` declared outside the test file whose value comes from a parse is not
seen.

The test spells the type's own `from_str` only by a path whose type segment is
exactly `T` (`T::from_str`, `<T as FromStr>::from_str`, or `T` qualified from
`crate`, `self`, `super` or the owner's crate, naming either no module or the
module path of the owner's file); `BigT::from_str` and
`super::other::T::from_str` leave the rule above in force. Re-exports and
inline modules are not resolved.

An annotated binding (`let v: Result<T, E> = "1".parse();`), another target
type (`app::T`, `_`, an alias), a chain or `String` receiver, a helper in
another file, and a commented or stringified call relate nothing and keep their
previous reading. A helper with no assertion lends no call. A change in a
private function below `from_str` is not related by this reading.
`parse_call_credit` pins both sides.

### A refused owner assertion beside an admitted weaker oracle (#5431)

A `weakly_exposed` finding asks for a stronger assertion. When a related test
also holds an `assert_eq!` on the owner that ripr refused, that refused
assertion may already be the exact oracle, so the request can be false.
`withhold_mixed_refusal_gap` rewrites a `weakly_exposed` finding with no
`static_limit_kind` to `static_unknown` under `rust_assertion_context_unresolved`
when at least one refused equality assertion calls the owner and every such
refusal is an analyzer limit (`AssertionRefusal::is_analyzer_limit`: an
unparsed or unplaced file, a glob or `#[macro_use]` that only may rebind the
macro). The classifier hands the decision over as an evidence marker, and the
pass drops the repair values like any withheld gap. It never raises a class.

The pass applies only when reach, infection and propagation are established
(`yes`) and the discriminator is the missing stage: a boundary input no test
supplies is a gap whatever a refused assertion compares. Only refusals in
tests that could have credited an oracle (`oracle_crediting_relations`) count,
as for the unestablished-context rule above; the macro named in the next step
is the standard `assert_eq!`.

Refusals that are not analyzer limits (a branch, a loop that may run zero
times, a gated module, a real rebinding) keep the gap, as do refused
assertions that do not call the owner: they could not have been its oracle,
or they are real gaps pinned by the runtime controls. A weak assertion alone
stays `weakly_exposed`.

"Calls the owner" is a callee identity, not a spelling (#6929). For a free-function
owner `parse`, only a bare or module-qualified `parse(..)` counts, whatever its
spacing. `Other::parse(..)` and `value.parse(..)` name a different function that shares
the name, so a refusal on them never fronts for the owner in the disclosed
"Not credited" note and never ranks ahead of the refusal that does call it. Method and
associated-function owners keep the name-based reading.

The same identity bounds the refusal scope. A refused assertion that calls only
such a namesake is not the changed owner's refused context: it does not make the
observe stage read `rust_assertion_context_unestablished`, it is not the
"Not credited" note even when no assertion calls the owner, and it neither keeps
nor withholds the gap through the analyzer-limit refusal scope. Its test row keeps
its own refusal tag. A refused assertion that calls no `parse` at all keeps its
reading.

### A test that fails on both versions (#10980, #21553)

A test whose assertions fail on the old and on the new version of the owner
cannot notice the change, so its inputs give no activation credit, and the
infection summary says so. Each version needs its own evidence: at least one
assertion that contradicts the owner's value there and that the owner pin
admits. Different assertions may show the two failures.

An assertion the pin refuses counts for neither version, as in `if false { .. }`,
after a `return`, or under a macro that may be rebound. It does not make a
passing test look broken, and it does not excuse live assertions that fail on
both versions.

### A TypeScript workspace walk cut short at its source cap or entry backstop (#11767)

TypeScript discovery counts at most `RIPR_TS_MAX_WORKSPACE_FILES` candidate
source files (20,000 by default; routed extensions minus the generated-name
family). Directories, assets and generated files do not consume that cap. A
separate total-entry backstop of five times the cap (100,000 by default) still
ends a walk over a huge non-source tree. A diff visits directories on changed
source paths first, then the immediate children of the containing directories
below the workspace root. This can admit a nearby test before the cut. Either bound sets the one `truncated` flag, so the disclosure names both
bounds rather than which tripped. When a bound trips, the test universe is partial, so a finding that would say no test
reaches the change rests on tests the walk may never have read.

When discovery was truncated, every TypeScript or JavaScript finding classed
`no_static_path` with no earlier `static_limit_kind` is rewritten through
`withhold_gap` to `static_unknown` under `typescript_workspace_discovery_truncated`.
The first unresolved edge names both bounds and the next step names the setting
(and the read budget) or a narrower root. Findings that have a related test
are not touched, and a walk that finishes under both bounds changes nothing.

The diff names what changed, so a changed source file the adapter accepts joins
the partial file set even when the walk stopped before reaching it. Without
that, a cut-short walk leaves the change with no owner and no finding at all.

This does not make the cut-short run complete: the limitation still marks the
outcome partial. Reference-tree pruning is separate work. Byte-read limits
follow the rule below.

### TypeScript workspace sources refused by a byte limit (#11985)

A finished discovery walk does not establish that no test reaches a change
when the workspace reader refused discovered sources under
`RIPR_TS_MAX_FILE_READ_BYTES` or `RIPR_TS_MAX_WORKSPACE_READ_BYTES`. An unread
source may contain the test itself or an import/call path connecting a test
to the changed owner. The refusal list from the bounded reader, before its
path samples are capped for display, is the evidence that the index is partial.

The total budget is spent on the files nearest the change (#21307). When it
cannot cover every discovered source, the TypeScript and Python adapters read
the changed files first, then the tests named after a changed file, then each
`conftest.py` above one of those files, then the remaining files by how deep a
directory they share with a changed one. A test below an unread `conftest.py`
is unknown, so that file comes before other neighbours. Path order could leave
the changed file itself unread and report nothing about the change. A workspace
that fits the budget is read in its discovery order, and its output
does not change.

A changed file that is still refused, for example because it is larger than the
per-file cap, is named before any other refused file, and its entry says that
its changes were not checked. When the changed files outnumber the sample, the
summary entry counts them.

When at least one workspace source was refused by either byte cap, every
TypeScript or JavaScript finding classed `no_static_path` with no earlier
`static_limit_kind` is rewritten through the shared `withhold_gap` owner to
`static_unknown` under `typescript_workspace_read_limited`. Its first
unresolved edge names the unread source count. Its next step names the
effective per-file and total byte limits, both environment settings, and a
narrower root as recovery. TypeScript actionability evidence is refreshed by
its existing producer to name the same limitation and recovery route;
canonical repair-gap and TypeScript repair-packet projection remain withheld.
The shared preview-confidence owner also derives the reasons again for
`static_unknown`: JSON and human output must say that whether a test checks
the behavior is unestablished, rather than retain the withheld claim that no
related test reaches the changed owner.

This rule preserves findings with observed related tests and any named limit
another producer already established. Discovery withholding runs first, so a
run that also stopped its walk retains `typescript_workspace_discovery_truncated`
on those findings. The existing per-path read-limit disclosures still mark
the run partial. A sufficient-budget read with a reachable test keeps the
test and its oracle; a finished read with no test keeps `no_static_path`.
Refusing the changed source itself still produces no owner or invented
finding. The byte caps and all reader refusals remain enforced.

### A future created but never polled (#13702)

Calling an `async fn` builds a future; its body runs only when something polls
it. A direct-call relation from a synchronous `#[test]` that writes
`let _f = fetch_len("abc");` and drops the future read as reach `yes` and a
`reachable_unrevealed` gap, though the changed line never runs in that test.

When the changed owner's declaration reads as `async`, every related test,
whatever its relation, is a `direct_owner_call`, every indexed test that names
the owner is one of them, no other function names the owner, every spelling of
the owner's name in the indexed files is its own declaration, one of those test
bodies or a plain `use` leaf (no `use … as …` rename, no `macro_rules!` or other
item naming it), and
each such test is a plain synchronous `#[test]` (only `#[test]` and lint
attributes) whose every owner mention is a call that is a bare statement, the
sole argument of `std::mem::drop(..)`/`core::mem::drop(..)` (or of a bare
`drop(..)` when no user-defined `drop` is indexed or brought into the test's
file), or the initializer of a `let` bound to `_` or to a name the test never
mentions again, in a body with no `.await`, `async`,
`block_on`, `block_in_place`, `Runtime`, `Handle`, `spawn` or `poll` spelling,
then the finding is rewritten through the shared `withhold_gap` owner to
`static_unknown` under `rust_future_never_polled`. The reach stage becomes
`unknown` with the summary "future created but never polled", infection
becomes `unknown` when it reads `yes` or `weak`, and the replaced reach and
infection evidence lines are dropped. Propagation reads the owner's own code
and is kept. The rule
runs in `apply_probe_and_oracle_limits` before the oracle-side limits.

An awaited call in `#[tokio::test]`, `block_on(owner(..))`, an async test
attribute, a binding used again, a future passed to another call, a closure
whose tail expression is the call, a mention inside a macro, a `use … as …`
alias or `macro_rules!` naming the owner, a user-defined `drop`, another
function naming the owner and a helper relation all keep today's reading. A
closure whose body drops the call as a statement
(`let c = || { fetch_len("abc"); }; c();`) still drops the future unpolled
and is named. Nothing is credited, no runtime is chosen,
and repair still does not start.

### Owner gated like an unread doc example (#14935)

The doctest admission (RIPR-SPEC-0279) refuses a fenced doc example whose
item carries a `#[cfg(..)]` it cannot prove true, or any `#[cfg_attr(..)]`,
between the comment and the item. anyhow's nightly-only examples wrap
themselves in
`#[cfg_attr(not(error_generic_member_access), doc = "# _ = stringify! {")]`
and run for real only with that cfg on, which is also the only build that
compiles the `#[cfg(error_generic_member_access)]` `provide` methods they
exercise. A changed `provide` read `reachable_unrevealed` from name-token and
same-file relations alone, and the anyhow diff-mode receipt scored four caught
mutants as false gaps.

Doctest registration now records, per doctested library root, the custom cfg
names that gate a refused runnable fenced example (plain, `rust` or an edition
fence):

- a `#[cfg_attr(P, doc = "..")]` line inside an open runnable fence gives
  the names `not(P)` requires on (`not(x)` stubs the example when `x` is off,
  so it runs only when `x` is on; `cfg_attr(x, ..)` runs it only with `x` off
  and gives nothing);
- an unprovable `#[cfg(P)]` after a runnable fence and before its item gives
  the names `P` requires on.

Only a document on a public production function counts, as for the admission
itself: rustdoc compiles no example inside a `#[cfg(test)]` module.

A name is required on when every combinator above it is a conjunction once
negations are pushed inward (`all(..)`, or `any(..)` under an odd number of
`not(..)`) and an even number of `not(..)` encloses it; `not(all(not(x), y))`
is `x || not(y)` and requires nothing. Only custom names count, the ones a build script or `RUSTFLAGS`
sets. `key = "value"` pairs (`feature`, `target_os`) and built-in names
(`unix`, `windows`, `debug_assertions`, `miri`, `target_*`, `test`, `doctest`,
`docsrs`, ..) gate ordinary code everywhere, and the match is library-wide,
not per item: anyhow's examples sit on `into_boxed_dyn_error` in `error.rs`
and exercise `provide` in `context.rs` through std's provider dispatch, which
no call edge shows.

When a `reachable_unrevealed` finding has reach `weak` (no indexed test is
seen calling the owner) and the owner's own or enclosing `#[cfg(..)]` gates,
as `unestablished_cfg_gates_of_fn` reads them, require one of those names on,
the finding is rewritten through `withhold_gap` to `static_unknown` under
`rust_gated_doctest_unread`. Reach, related tests and stages are unchanged.

A test seen calling the owner, a gate on another name, an owner behind
`not(x)`, `any(x, y)` or `not(all(not(x), y))`, a shared built-in or `feature` gate, an example that
is not refused, a `cfg_attr` that adds no doc text, an example item behind
`cfg(not(x))`, an example stubbed out under `cfg_attr(x, ..)`, a refused
example inside a `#[cfg(test)]` module, a `weakly_exposed` finding, an owner whose gates do not read
and an owner outside a doctested library keep today's reading. A gate on an
enclosing `mod` or `impl` of the example is not collected. Nothing is
credited.

### String-literal text outside every function (#13843)

A row of a `static` help table (`summary: "Print a completion script.",`) has
no owning function, so no test can be seen calling it. The only tests ripr
relates share the file or a name token. Reach read `weak`, a neighbour's
assertion was graded as if it observed the row, and a copy edit of ten help
summaries read `weakly_exposed` ten times, each next to an unrelated test,
although a golden-file test rendered through the binary pins every byte.
#13896 removed the prose-word links; the class and the next step stayed.

`unowned_literal::withhold_unowned_literal_gap` withholds a `weakly_exposed`
or `reachable_unrevealed` finding with no `static_limit_kind` and reach `weak`
through `withhold_gap`, as `static_unknown` under
`rust_unowned_literal_reader_unresolved`, when every link holds:

- the probe has no owner and no indexed function spans its line;
- the diff pairs the changed line with one removed line by position
  (`ChangedFile::replaced_line_counterpart`), and the two differ only inside
  string literals, read by the shared `string_literal_spans` scan. A one-line
  struct row (`C { id: "init", w: 1 },`) yields a probe for each side; the
  base-side probe has no head text and sits at the coordinate where its
  replacement run starts, so its pair is the one paired removed line recorded
  there whose text is the probe expression. Two such lines with the same text
  are no pair;
- every related test is a proximity relation
  (`RelationReason::establishes_reach` is false);
- no test assertion contains, quotes included, a string literal the head
  side added. The base-side probe relates through the old text, so a test
  updated to quote the new text relates only to the head-side probe;
  withholding the base side would then say no test reads a row the head side
  says a test asserts.

Reach and stages are unchanged. The withheld finding links no test: its
proximity relations never reach the text, so they are dropped and counted in
a `proximity_tests_unlinked:` evidence line instead of pointing an agent at an
unrelated assertion. A test whose assertion quotes
the changed literal whole is related by `assertion_target_affinity`, which
establishes reach for a probe with no function owner, and keeps its reading.
A changed identifier, number or call beside the literal, an added line, a
row inserted beside an edited row (an unequal run pairs neither line, and the
probe's display `before` text is not a counterpart), a literal inside a
function body, and a line that begins or ends inside a
multi-line string keep today's reading. Nothing is credited: the golden-file
test is not read as an oracle.

### An exact check of the object a method changes (#22603)

`headers.retain(keep); assert_eq!(headers["te"], "trailers");` calls a method
that takes `&mut self` and returns nothing, so its result can show only in the
object, and the test compares the object. No assertion text names the changed
call inside the method, so the finding read `weakly_exposed`, while its own
next step said that the assertion may already notice the change.

`receiver_state::withhold_receiver_state_gap` withholds a `weakly_exposed`
finding of the family `call_deletion`, `side_effect` or `field_construction`
as `static_unknown` under `rust_receiver_state_unresolved` when every link
holds:

- the discriminator is unconfirmed only because no assertion names the changed
  expression, and no missing discriminator is named. A finding that names an
  input the tests do not use keeps its gap;
- the owner takes `&mut self` and its signature has no return type;
- a test related by `direct_owner_call`, not `#[ignore]`, calls the owner as a
  statement of its own block on a plain local that the test built as a value of
  the owner's type. A method of the same name on another type, such as `insert`
  of a standard map in the same test, is no call of the owner;
- a later strong assertion of that block reads the local, and every statement
  between the two that names the local is an assertion;
- the assertion compares content: no count or status projection
  (`map.len()`, `map.is_empty()`), no field the owner does not name, and no
  getter of the same type whose body reads only fields the owner does not name.

Two shapes keep the gap because ripr follows them already:

- the changed line only appends to a field (`self.log.push(x);`, `insert`,
  `extend` and the like) or assigns one (`self.balance += amount;`). The field
  readings decide those, and a pre-seeded or restated field is a real gap;
- the changed line is the last statement of the owner and a call whose reach
  into the object is known: `&mut self.low` arguments, or a callee whose body
  reads and writes fields only. The test must then read one of those fields.
  Code after the changed line can carry the change to another field, so the
  bound holds for the last statement only.

The next step names the test and the assertion and asks the reader to undo the
line and run it. A changed match arm keeps its gap: a test of a sibling arm
does not run it (#5432). Nothing is credited.

## Scope boundary

- Rust check findings, the TypeScript truncated-discovery and byte-read-limit
  rules, and the named panic-outcome limitation in repository seam evidence
  described above. The separate pilot seam rule for unresolved reach is
  RIPR-SPEC-0230 (#5569).
- `weakly_exposed` findings are out of scope except for the framework
  oracles above and the profile-dependent `debug_assert_eq!` above (which the
  owner pin would credit as `assert_eq!`): a credited weak oracle is read
  evidence even when a stronger assertion was refused. String-literal text
  outside every function (#13843) is the other exception: its weak oracle
  belongs to a test related only by file or name token, which is not read
  evidence about the text.
- Two broader rules were built and dropped. Withholding every refused-context
  gap hid the runtime-controlled gaps above. Withholding `weakly_exposed` when
  a strong oracle's text does not name the changed arm hid the sibling-arm
  gaps that the `match_arm_*` integration tests pin (#5432).
- A third, withholding reach with no retained related test, moved no corpus
  case and withheld four correct fixture gaps, so it was dropped too.

## Required Evidence

- Unit tests pin the withholding, its confidence rescore, idempotence, the
  marker contract, and that named limits and non-gap classes are untouched.
- Unit tests pin `is_analyzer_limit` for each refusal kind and attribute.
- `shared_cfg_gate_owner_pin.rs` pins the shared-gate exception (#9643): the
  nested `cfg(feature)` module and a spelling-insensitive shared gate read
  `static_unknown`, while an ungated owner, another feature, `cfg(any())` and
  an ignored test keep the gap. Its out-of-line rows (#14463) read a shared
  gated `mod name;` declaration as `static_unknown` for the owner's own file
  and for sibling files, and keep the gap for a test-only declaration,
  different declarations and `cfg(any())`, and for an ignored test, an
  expected-panic test or a conditional assertion under a shared declaration.
- A paired fixture: a `cfg(feature)` test whose feature is off by default is
  withheld (`gap_withheld_feature_gated_test`); an `#[ignore]` test keeps the
  gap (`gap_kept_ignored_test`).
- `native_host_test_gate.rs` pins `any(unix, windows)` as an ungated test and
  `unix`, `windows` and `not(any(unix, windows))` as refused (#22552), and the
  native-host negation (#17399): a
  test under `not(target_family = "wasm")`, a `wasm32` arch negation or
  their `any`/`all` forms reads `exposed` like the ungated control, while a
  positive wasm gate, `not(unix)`, `not(target_os = "linux")`, a mixed
  `not(any(wasm32, unix))`, and a Cargo configuration that sets or may set
  `[build] target` (an `include` of another file among them, #17877) do not.
- `native_host_compiled_out_items.rs` pins the positive form (#17829): a
  wasm-only `use .. as test` and a wasm-only item macro read `exposed` like
  the file without them, while the same lines ungated, under `cfg(unix)`, a
  feature, `target_os = "wasi"`, a negated wasm gate, a mixed `any(..)` or a
  configured build target do not.
- `default_feature_test_gate.rs` pins the default-feature rule (#8780): a
  file, function or `all(test, ..)` gate on a feature in the default closure
  reads `exposed` like the ungated control, while a non-default feature, a
  negation, a gate with a second unresolved atom and a sibling package's
  default do not. The same file pins the rule on a `mod name;` declaration
  (#14116): a default-enabled declaration gate reads `exposed`, and a
  non-default feature, a negation, a second unresolved atom and a
  `cfg_attr` on the declaration do not. A root-qualified `std::assert_eq!`
  under the same gate takes the targeted source-provenance route and reads
  the same way. `default_feature_gate_tests` and
  `a_test_gate_resolves_with_test_as_the_build_flag` pin the scan and the
  evaluator.
- `pinned_shape_limit.rs` pins each shape's withholding and the controls that
  keep the gap: `Option::map`, another exit, a non-exact, non-isolated,
  ignored or `#[should_panic]` pin, the RIPR-SPEC-0265 empty slice, an effect
  on a value the owner does not return, and an `if` guard exit.
  `a_result_taken_apart_with_let_and_checked_part_by_part_is_not_a_gap`,
  `a_returned_tuple_checked_part_by_part_is_not_a_gap`,
  `a_method_call_pin_through_a_closure_argument_is_not_a_gap` and
  `a_result_taken_apart_and_checked_in_part_keeps_the_gap` pin the bound and
  receiver forms (#21258).
- Every runtime control in `owner_pin_execution` and `match_arm_*` keeps its
  class. The one control that changes, an unresolved `#[macro_use]` whose test
  catches the mutant at runtime, moves from a false gap to `static_unknown`.
- On the verdict corpus, false actionable falls and false silent and false
  exposed do not rise.

## Measured effect

Verdict corpus (203 cases, corpus 2026-10-04.8), measured against main at
80975c807 (#5359 merged):

| Rate | Before | After |
| --- | --- | --- |
| False actionable (of discriminated) | 58/106 | 57/106 |
| False actionable, upstream cases | 7/20 | 6/20 |
| False exposed (of not fully discriminated) | 6/97 | 6/97 |
| False silent (of not fully discriminated) | 0/97 | 0/97 |
| Abstained | 58/203 | 59/203 |

The first measurement, on the 34-case corpus 2026-10-04.3 on top of #5359,
moved false actionable on upstream cases from 9/20 to 8/20 through the same
single case.

serde `format_u8` hundreds moves from `reachable_unrevealed` to
`static_unknown`. No existing fixture golden changes class. The remaining false
gaps are `weakly_exposed` (sibling-arm oracles #5432; refused assertions behind
a credited weak oracle) and semver `op()` (reach with no retained test, #5344).

## Non-Goals

- Crediting any assertion, or changing equality admission.
- Evaluating Cargo features or `cfg` predicates, beyond a plain gate that the
  package's default features prove true (#8780), or a negated WebAssembly
  target (#17399) or `any(unix, windows)` (#22552) on a native host build.
- A population claim. The rates describe the corpus only.

## Acceptance Examples

- serde `format_u8`, `n >= 100` rewritten as `n > 99`: `test_format_u8`
  carries `#[cfg(any(feature = "std", not(no_core_net)))]`, ripr refuses its
  `assert_eq!`, and the finding is `static_unknown` with
  `rust_assertion_context_unresolved`, naming `test_format_u8`.
- `owner_return_pin_if_false`: the assertion sits in `if false { .. }`; the
  finding stays `reachable_unrevealed`.

## Test Mapping

- `crates/ripr/tests/refused_assertion_beside_weak_oracle.rs::an_analyzer_limit_refusal_beside_a_weak_oracle_is_not_a_gap` (#5431)

Recording credit is exercised by `crates/ripr/tests/recording_double_credit.rs`:
`exact_recorded_argument_is_credited`,
`assertion_diagnostic_arguments_cannot_supply_recording_credit`,
`a_double_declared_in_the_test_module_is_credited`,
`primitive_slice_setup_and_later_append_keep_the_exact_pin`,
`missing_argument_transfer_is_never_credited`,
`recording_credit_preserves_observer_and_receiver_refusals`,
`user_read_methods_do_not_supply_recording_credit`,
`user_push_dispatch_cannot_supply_recording_credit`,
`hidden_execution_and_module_value_twins_cannot_supply_credit`,
`a_scalar_shadow_drops_slice_provenance`,
`the_changed_call_cannot_hide_execution_in_format_arguments`,
`fixture_setup_owns_only_exclusively_acquired_roots`, and
`plain_test_cfg_uses_the_shared_predicate_authority`.
The framework recorder positive is now
`a_hand_written_recorder_compared_by_field_is_credited`. The
`a_hand_written_recorder_compared_by_field_is_withheld` catalog entry below is
its historical name. The framework suite retains the concrete/collection/count/order
controls.

Tests in `crates/ripr/src/analysis/classify/gap_admission.rs`:

- `analyzer_limit_refusals_withhold_the_gap_and_name_the_test`
- `withholding_drops_the_gap_confidence_bonus_and_never_raises_a_score`
- `an_unmarked_refusal_keeps_the_gap`
- `a_marker_without_the_refused_observe_keeps_the_gap_and_is_consumed`
- `an_existing_named_limit_and_non_gap_classes_are_untouched`
- `withholding_twice_adds_one_stop_reason`
- `a_panic_macro_is_read_by_its_own_name`
- `a_should_panic_test_expects_the_owner_panic_only_when_the_message_matches`

Tests in `crates/ripr/src/analysis/classify/framework_oracle.rs` and
`crates/ripr/tests/framework_oracle_limit.rs`:

- `a_mock_closure_counts_only_when_it_reads_a_named_argument`
- `an_arm_chosen_by_the_environment_is_withheld` and its keeps-the-gap control
- `an_expect_debug_literal_is_withheld` and its keeps-the-gap control
- `an_unredacted_insta_field_is_withheld` and its keeps-the-gap control
- `unread_insta_selectors_withhold_changed_fields` retains typed uncertainty
  for constant selectors, named and match-prefixed maps, mixed literal/constant
  keys and inline expected text, while unrelated snapshot operands keep a gap.
- `insta_settings::unread_settings_withhold_both_fields` and
  `insta_settings::with_settings_withholds_both_fields` exercise the public
  classifier on both the redacted field and its unredacted sibling; controls
  preserve literal redactions, constant selectors, ordinary inline snapshots,
  exact field assertions and owner binding.
- `fixtures/fixture_receiver_coincident_data` and its independent honesty case
  retain equal-column, single-row product/sum and all-zero product/sum refusals.
- `fixture_receiver_literal_pin_reads_helper_data` and
  `a_fixture_receiver_shape_that_differs_keeps_the_finding` and
  `fixture_receiver_credit_requires_readable_carried_data`,
  `fixture_receiver_projection_edit_needs_distinct_literal_totals`,
  `fixture_receiver_unread_old_pipeline_supplies_no_pin`,
  `fixture_receiver_equivalent_binding_edits_keep_degenerate_literals` and
  `fixture_receiver_gate_does_not_lend_propagation_to_a_forwarding_entry_pin`
- `a_hand_written_recorder_compared_by_field_is_withheld`,
  `a_recorder_shape_that_differs_keeps_the_finding` and
  `a_vec_pushed_into_by_the_changed_call_keeps_the_gap`

Tests in `crates/ripr/src/analysis/classify/implicit_call.rs` and
`crates/ripr/tests/implicit_call_limit.rs`:

- `method_calls_need_a_dot_receiver_and_a_whole_name`
- `operator_syntax_is_read_per_trait`
- `a_returned_iterator_used_from_the_back_is_not_a_gap`,
  `a_returned_iterator_not_used_that_way_stays_a_gap`,
  `a_returned_iterator_whose_impl_may_not_run_stays_a_gap`,
  `a_returned_iterator_in_a_test_that_may_not_run_stays_a_gap`,
  `an_own_method_that_runs_instead_keeps_the_gap` and
  `a_returned_guard_is_dropped_unless_the_test_keeps_it` (#22116)
- `a_scope_end_carrier_credits_the_destructor`,
  `a_destructor_without_a_scope_end_carrier_is_never_credited`,
  `a_vec_handle_carrier_credits_only_the_pushed_value` and
  `a_predicate_in_a_destructor_is_never_credited`
  (`crates/ripr/tests/sibling_effect_oracle.rs`, #10814)
- `a_drop_impl_reached_at_scope_exit_is_withheld`,
  `an_iterator_impl_reached_through_collect_is_withheld`,
  `a_dyn_trait_method_called_on_an_untyped_receiver_is_withheld`
- keeps-the-gap controls (each asserts a gap remains and the limit is absent):
  `an_operator_impl_controls_keep_the_gap` (no test names the type, smoke
  test, wrong operator, ignored test), `a_dispatch_shape_that_differs_keeps_its_class`
  (never calls the method, never names the type) and
  `a_test_local_shadow_trait_keeps_the_gap` and
  `a_workspace_trait_named_like_an_operator_trait_is_not_the_operator`.
  `an_operator_impl_controls_keep_the_gap` also holds the provably unrelated
  shapes (an operator on integers beside an unused `Money`, operands bound to
  another type, a discarded result) and
  `a_dispatch_shape_that_differs_keeps_its_class` the receiver of another
  type; `an_operator_bound_through_lets_is_credited_when_typed` pins the forms that
  are credited (a bound result, a destructured result, bound operands, a reassigned accumulator) and
  the one that stays withheld (a helper's value) (#9540). The `rust_trait_impl_shadow` and
  `rust_trait_parent_shadow` goldens pin the same shadow rule.

Tests in `crates/ripr/tests/operator_call_credit.rs` and
`crates/ripr/src/analysis/classify/related_tests/operator_dispatch.rs`
(#9567):

- `repo_operator_cap_uses_uncapped_direct_relations` exercises the repository producer and its capped fallback;
  `capped_rows_do_not_hide_a_named_operator_call` and the crowded named-call controls in `a_credit_no_assertion_confirms_is_withheld_not_a_gap` preserve pre-cap decisions and operator-only withholding (#10625).
- `typed_operands_reach_each_operator_impl` (`Add`, `Sub`, `Neg`, `Not`,
  `AddAssign`) and `an_operator_impl_reached_through_the_operator_is_credited`
- `operands_that_are_not_established_as_the_impl_type_stay_unrelated`
  (integers, references, a method chain, a longer expression, a field, a
  binding of another type, a discarded result, a parameter, a shadowing
  `let`), `a_second_impl_of_the_trait_for_the_type_is_not_attributed` and
  `a_type_the_test_redeclares_is_not_the_impl_type` and
  `generic_arguments_are_not_shift_operators`,
  `a_binary_minus_after_a_block_is_not_negation` and
  `a_macro_that_may_generate_a_second_impl_is_not_attributed`,
  `a_macro_defined_in_a_sibling_file_may_generate_a_second_impl`,
  `a_comparison_before_a_plus_does_not_hide_the_operator`,
  `an_owned_operand_reaches_the_owned_impl_beside_a_reference_impl`,
  `an_operator_inside_stringify_is_text_not_a_call`,
  `reference_operands_do_not_reach_the_owned_impl` (an operator picks its
  impl by the operand's exact type, so `&T` operands, bound or literal, never
  credit the owned impl) and
  `every_binary_and_assigning_operator_reaches_its_impl`
- `the_left_operand_is_a_whole_path_with_one_group`,
  `a_left_operand_that_is_only_a_tail_is_refused` and
  `the_unary_operand_is_a_whole_path`

Tests in `crates/ripr/src/analysis/classify/owner_pin/tests.rs`:

- `analyzer_limit_refusals_are_limits_of_ripr_reading`
- `refusals_that_can_keep_an_assertion_from_running_are_not_limits`
- `an_outcome_settling_attribute_is_the_refusal_wherever_it_sits`
- `inert_attributes_keep_the_pin_and_rebound_or_gating_ones_refuse_it`
- `a_return_guard_that_spares_the_expected_value_is_an_analyzer_limit`
- `a_direct_call_name_is_one_bare_call_ending_the_subject`

Integration: `crates/ripr/tests/owner_pin_execution.rs`
(`owner_pin_matched_static_and_runtime_controls`,
`macro_use_module_admission_matches_runtime`) and
`crates/ripr/tests/should_panic_limit.rs`
(`a_should_panic_test_on_a_changed_panic_guard_reads_as_static_unknown`,
`a_panic_outcome_the_rule_does_not_cover_keeps_the_gap`) and
`crates/ripr/tests/call_budget_limit.rs`
(`a_saturated_related_test_line_withholds_the_gap_under_the_budget_reason`,
`saturation_that_does_not_limit_the_proof_keeps_the_finding`,
`an_independently_established_positive_keeps_its_class`,
`a_saturated_test_past_the_related_row_cap_still_withholds_the_gap`,
`an_already_unknown_finding_names_the_budget_and_drops_call_derived_absence`), plus the unit test
`crates/ripr/src/analysis/classify/gap_admission/tests.rs::a_related_test_line_at_the_call_budget_withholds_a_gap_and_names_an_unknown`.

Repository seam selection (#12977):
`crates/ripr/src/output/pilot/tests/panic_outcome.rs`
(`named_panic_limit_withholds_pilot_and_brief_without_reclassifying`,
`weak_asserting_should_panic_control_stays_actionable`) and
`crates/ripr/tests/task_first_facade.rs`
(`pilot_and_brief_withhold_the_should_panic_limitation`) follow the real
`#[should_panic]` producer through pilot ranking, withheld counts, evidence
records and agent brief selection, with a weak asserting control that remains
actionable. The assertion-free fixture also has unknown propagation, so it
proves named-reason preservation. The CLI test also adds a snapshot with
`snapshot_strength = "none"`: its kind supplies propagation while the configured
strength grants no discrimination. That case requires the named panic limit
and concrete stages before checking the ranking and brief omission, so it
distinguishes named-only selection from stage-based withholding.
The pure analysis producer test
`an_unrevealed_seam_names_the_typed_limit_once_without_reclassifying` in
`crates/ripr/src/analysis/test_grip_evidence/panic_outcome/tests.rs` preserves
concrete stage facts and classification while adding the named marker.
The output test `named_panic_limit_with_concrete_stages_withholds_pilot_and_brief`
in `crates/ripr/src/output/pilot/tests/panic_outcome.rs` separately copies the
real producer's named summary into a controlled concrete-stage consumer pair.
The marked seam is withheld while the otherwise identical, unmarked
`ReachableUnrevealed` seam remains selectable.

Repository field-snapshot selection (#13278):
`crates/ripr/src/analysis/test_grip_evidence/tests/framework_snapshot.rs`
covers the shared external snapshot, unread settings, inline configuration,
constant selector and literal redaction decisions in both full and compact
evidence. Its late-witness control requires the directly related snapshot
test to rank beyond the compact cap before checking the marker. Wrong-owner
and shadowed values, ordinary inline snapshots, non-code configuration words,
weak assertions and an independent exact field assertion keep their semantics.
`crates/ripr/src/output/pilot/tests/framework_snapshot.rs` compares identical
classes and stages with and without the producer's named summary; only the
marked entry is withheld. It checks repair eligibility, category, reason,
route and inspection preservation as well as pilot and brief selection.
`crates/ripr/tests/task_first_facade/field_snapshot.rs` requires real field
seams, the exact marker and five concrete stages before checking native pilot
and brief behavior, with literal-redacted, weak, exact, unrelated and inline
controls. A weak test whose name equals the marker must retain all three
actionable seams and exact field briefs. Full/compact and consumer controls
also reject source mentions in other stage summaries. A warm-cache read must
preserve the evidence and selected count.

Producer-owned panic markers (#13291):
`crates/ripr/src/analysis/test_grip_evidence/tests/panic_marker.rs` follows
ordinary test-name collisions, genuine panic uncertainty, a weak asserting
control and combined panic/snapshot uncertainty through full and compact
evidence. The combined control first requires the framework reader's own
uncertainty witness, then requires preservation of the established panic
marker. `source_mentions_do_not_manufacture_a_panic_limitation` checks
selection, repair, brief and projection with otherwise unchanged concrete
evidence and with an independently unknown stage. The public controls in
`crates/ripr/tests/task_first_facade/panic_marker.rs` require exact seam
identities, classes, all five states, pilot counts, field briefs and a warm
cache hit for the name-only pair. Three independent corpus cases pin absent
panic/framework markers for ordinary names and the genuine panic marker's
precedence over a competing field-snapshot witness. The existing genuine
`pilot_and_brief_withhold_the_should_panic_limitation` stimuli and expected
selection remain unchanged, including its all-concrete-stage case.

`crates/ripr/tests/indirect_owner_limit.rs` (function value, pointer binding,
local and known executors, item macro, expandable item macro and its second-arm,
repetition and `#[macro_export]` controls, inert-macro, `cfg_attr` and
trailing-comment controls), `syntax::generated_owner_macros::tests` (every
refusal of the bounded expansion) and `facts::macro_generated_owners::tests`
(line pinning and the old side) and `cfg_predicates::tests::cfg_attr_introduces_test_only_under_a_predicate_known_true`.

Fixtures: `gap_withheld_feature_gated_test`, `gap_kept_ignored_test`.

The blanket-impl-hop controls (#6732) are also in
`crates/ripr/tests/indirect_owner_limit.rs`; the blanket identity unit
controls are in `classify/transitive_reach.rs` tests.

`crates/ripr/tests/typescript_truncated_discovery.rs` (a finished walk keeps
`no_static_path`; a truncated walk withholds it, names the cap, keeps the changed
file in scope and leaves the outcome partial).

`crates/ripr/tests/typescript_read_budget.rs` invokes the real CLI with
child-local byte limits. Both a per-file refusal and an aggregate-budget
refusal of an existing reachable test withhold the false `no_static_path` and
expose the named limit, matching actionability, recovery, and partial outcome.
Both cases check the confidence reason in JSON and the rendered human digest
and full report, rejecting the stale no-related-test claim.
Sufficient budgets retain that test's exact-value boundary witness; a finished
read with no tests retains `no_static_path`; an observed test's whole finding
is unchanged beside an unread unrelated source; and a refused changed source
does not fabricate a finding. The shared withholding unit test also pins
idempotence, zero-refusal behavior, other classes, and existing typed limits.

The never-polled future rule (#13702) is exercised by
`crates/ripr/tests/unpolled_future_limit.rs` and the fixtures
`rust_async_future_unpolled`, `rust_async_future_awaited_control` and
`rust_async_future_block_on_control`.

The changed-object rule (#22603) is pinned by
`crates/ripr/tests/receiver_state_check.rs`: the forms that lose the gap, and
the forms that keep it.

Wire strings are pinned by
`crates/ripr-contract/src/domain/language/tests.rs::static_limit_kind_wire_strings_are_stable`
and `crates/ripr-contract/src/domain/probe/tests.rs::stop_reason_glosses_are_clean_prose`.

## Implementation Mapping

- `crates/ripr/src/analysis/classify/effect_carrier/recording.rs` establishes
  the bounded transfer; `classifier/evidence.rs` and `classify/reveal.rs` carry
  its assertion-local admission through the existing reveal decision.
  Plain test-gate recognition uses `facts::cfg_predicates`, preserving the
  shared source-role predicate authority.

- `crates/ripr/src/analysis/classify/owner_pin.rs`:
  `AssertionRefusal::is_analyzer_limit`.
- `crates/ripr/src/analysis/classifier/evidence.rs` computes the refusal
  scope; `crates/ripr/src/analysis/classifier/finding.rs` marks the finding.
- `crates/ripr/src/analysis/classify/gap_admission.rs` owns the decision.
- `crates/ripr/src/analysis/classify/framework_oracle.rs` owns the field
  snapshot reader; `test_grip_evidence/framework_snapshot.rs` adapts that
  decision to full and compact repository evidence without changing stages.
- `crates/ripr/src/output/evidence_record.rs` owns the shared recommendation
  filter and limitation projection; `analysis/repair_route.rs` honors the
  same typed marker for repair admission.
- `crates/ripr/src/analysis/classify/implicit_call.rs` owns the implicit-call
  rule (#9441); `implicit_call/returned_value.rs` follows the values a function
  returns (#22116).
- `crates/ripr/src/analysis/classify/indirect_owner.rs` owns the
  indirect-owner decision.
- `crates/ripr/src/analysis/syntax/generated_owner_macros.rs` owns the bounded
  owner-macro expansion and `crates/ripr/src/analysis/facts/macro_generated_owners.rs`
  the synthetic owner fact pinned to the invocation (#9478).
- `crates/ripr/src/analysis/classify/unpolled_future.rs` owns the
  never-polled future decision (#13702).
- `crates/ripr/src/analysis/classify/unowned_literal.rs` owns the
  string-literal-outside-every-function decision (#13843).
- `crates/ripr/src/analysis/classify/receiver_state.rs` owns the changed-object
  decision (#22603).
- `crates/ripr/src/analysis/language/rust/mod.rs` calls it last in
  `apply_probe_and_oracle_limits`.
- `crates/ripr/src/analysis/language/typescript/mod.rs` applies byte-read
  withholding from the bounded reader's refusal list after discovery
  withholding; `crates/ripr/src/analysis/language/typescript/actionability.rs` keeps the producer-owned
  actionability fields aligned with the resulting named limit.
- `crates/ripr-contract/src/domain/language.rs` and `crates/ripr-contract/src/domain/probe.rs`
  own the new wire values.

## Metrics

- `verdict_corpus_false_actionable_rate`
- `verdict_corpus_false_verdict_rate`
