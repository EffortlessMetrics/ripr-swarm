# RIPR-SPEC-0120: Rust Macro-Wrapped Assertion Limitation

Status: accepted

Owner: product / swarm

Created: 2026-06-20

Linked issues:

- First-run-trust / P3 Rust macro limitation taxonomy: name custom
  assertion-like macro observers separately from reach-blocking macro calls.

Linked PRs:

- This PR

Support-tier impact:

- None for support-tier status. This spec adds one additive
  `static_limit_kind` value, `rust_macro_wrapped_assertion_unresolved`.
- Classification stays reachable-but-undiscriminated. The value names an
  unresolved assertion macro, not a reach claim, oracle claim, repair packet, or
  macro expansion proof.
- No `schema_version` bump is required because `static_limit_kind` is already
  additive optional finding metadata.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- Update `docs/OUTPUT_SCHEMA.md`, `docs/STATIC_LIMITS.md`, and
  `.ripr/traceability.toml`.
- No new crates, dependencies, workflow permissions, runtime executors, macro
  expansion, rustc driver integration, or LSP-specific behavior.

## Problem

RIPR can already recognize direct Rust owner calls in tests. A real repository
may then observe the result through a custom assertion macro such as
`assert_result!(actual, expected)`. RIPR does not expand or classify that macro,
so a plain `reachable_unrevealed` result hides the most useful first-run fact:
there is a related test, but the discriminator is behind an unsupported macro
observer.

## Behavior

After normal Rust classification, if a finding:

- is `reachable_unrevealed`;
- has related Rust tests;
- has no selected recognized oracle; and
- at least one related test body invokes an assertion-like macro that is not in
  RIPR's known assertion macro set,

then set:

```text
static_limit_kind = rust_macro_wrapped_assertion_unresolved
```

The finding also emits witness and structured limitation-detail evidence using
the shared prefixes for:

- last established edge;
- first unresolved edge;
- analyzer route;
- non-claim.

The analyzer route is:

```text
analysis/rust-macro-assertion-oracle
```

### Weakly exposed by a proximity oracle (#7089)

A finding can read `weakly_exposed` only because a test that merely shares the
owner's file (`same_test_file`, `same_module` or a name-token relation) holds a
weak recognized oracle, while every test that calls or reaches the owner has
none. The same limit applies to that finding when all of these hold:

- the finding is `weakly_exposed` and has no static limit yet;
- the related-test window is complete (no matched test was truncated away),
  or the reveal producer established the following oracle-scope conditions
  from its complete admitted rows before the display cap. The latter is an
  internal limitation fact: hidden rows never supply a witness or oracle;
- at least one related test has a direct relation (not proximity and not
  name-only: `same_test_file`, `same_module`, `weak_token_substring` and
  `owner_named_test` do not count), and no such test, nor any test without a
  relation reason, has a recognized oracle or an assertion ripr refused to
  credit (`assertion_not_credited`);
- at least one proximity or name-only test does hold a recognized oracle;
- one of the direct tests invokes an assertion-like macro outside the known
  set, and the macro's delimited arguments make a bare call `owner(`, read
  with comments and strings masked. A path- or method-qualified call
  (`Bar::new(`, `x.len(`) may name another item with the same last segment
  and does not count, nor does an argument list that runs past a `;` or holds
  a `'` (char literals are not masked and can unbalance the delimiters).
  A call inside a nested macro input does not count
  (`stringify!(owner(1))` never evaluates its tokens). A bare owner call
  outside nested macro inputs still counts beside an opaque expected-value
  macro, as in `assert_data_eq!(render_float(-0.0), snap_str![["-0.0"]])`
  (#9644). Neither that expected text nor the helper's name supplies oracle
  credit: resolving its actual comparison semantics remains separate;
- the parser established the owner as a free function. For a method owner
  (`impl Cart::total`) or a trait default method a bare `total(` can only be
  another item, so the path does not run; the lexical fallback leaves the
  context unknown, so it does not run there either.

The class stays `weakly_exposed`; the finding names the limit instead of
reporting a gap. An owner value that reaches the macro only through a binding,
or a direct test that also holds a recognized oracle, keeps the gap.
The next step is to inspect the macro definition and run the existing test;
unresolved semantics do not justify telling the user to add an assertion.

### Same-file macro whose arms show a recognized assertion (#9122)

A macro defined in the test's own file is not unresolved when every arm of its
unique, un-gated, in-scope `macro_rules!` definition itself contains an
assertion the ordinary extractor recognizes (`assert_eq!`, `assert!`, ...) over
a `$fragment` that arm's matcher binds, and the test calls it as a plain
statement of its own body. A tautology (`assert!(true)`, `assert_eq!(1, 1)`,
`assert_eq!($x, $x)`), a self-recursive macro and a call whose argument count
no arm takes credit nothing. Only the asserted operands count (the first for
`assert!`, the first two for `assert_eq!`/`assert_ne!`); a fragment that
appears only in a diagnostic message does not attribute the assertion. A
transcriber with a branch, loop, `match`, closure, early exit or repetition
credits nothing, because its assertion may not run. An unrelated assertion on
the same line as the call does not suppress the credit. When every recognized
oracle of a `weakly_exposed` finding is such an unknown-grade macro credit, the
finding keeps this limit (it is not reported as a gap), since the macro's
discrimination remains unresolved. Only the oracles of directly related tests
count: a recognized oracle in a test related by file or module proximity alone
(a strong `assert_eq!` on another function) neither hides the limit nor makes
the finding a gap (#7089). The credited macro need not be spelled `assert_*`
(`check_eq!`); its own spelling is the witness the limit names. The call then earns one oracle of kind `unknown`
and strength `unknown`, never `weak` or stronger, so it records that an
assertion exists without grading what it pins (except for an exactly
expandable macro, above). A hand-rolled
`if bad { panic!() }` body, a macro that only logs, a macro with one arm that
shows no assertion, a duplicate, imported or cfg-gated definition, a macro
from another file or crate, and a call in a closure, branch or `use`-bearing
test keep this limit.

A `macro_rules!` defined as a statement of the test function's own body is read
by the same rules, but its textual scope is that function body only (#17763): a
call after the definition in the same body is credited as above, while a sibling
test that calls the same name, a second definition in scope at once, and a name
that is also defined at module level or as a `macro` item credit nothing.

### Exactly expandable same-file macro (#10650)

A definition gated by exactly `#[cfg(test)]` is read as in scope: a `#[test]`
function exists only in a test build, so the macro exists wherever the call
does. Any other `cfg` still refuses the definition.

A call of such a macro that expands exactly is read as the assertion it
stands for, graded like the same assertion written out. The macro has one arm,
whose matcher is only comma-separated `$name:expr` fragments, and whose
transcriber is a single assertion macro statement. The call's own argument
text replaces each fragment (parenthesized unless it is a plain path, call or
literal), and the ordinary extractor grades the result. The call earns that
oracle in place of the `unknown` credit when the call's text occurs once in the
test, the expansion is not a tautology, and its grade is above `unknown`. The
test body and the owner-pin file scan then read the expansion at the call's
lines, so every later stage sees an ordinary assertion and the line count is
unchanged. A wrapped assertion therefore classifies exactly like the written-out
one and never moves a finding past it. Several arms, any other fragment kind
(`literal`, `ident`, `ty`, ..), a repetition, a transcriber of more than one
statement, an argument whose commas cannot be split reliably (a turbofish or a
closure) and a tautology after substitution keep the `unknown` credit and this
limit.

### Helper call with a macro among its arguments (#9122)

An `assert_*` helper call (`common::assert_matches(snapbox::file![..], cmd)`)
whose arguments contain a macro is still recognized as a helper call when its
callee, the text before the first `(`, is the `assert_*` path. The macro hides
what the call compares, so the call is graded `unknown` and never exact, even
for an equality-named helper. A macro invocation (`assert_eq!(..)`) or a
macro in the callee position is not a helper call. Negation and inequality
arguments (`!x`, `a != b`) do not change this grade.

### Row of a test that checks only through an unread macro (#15237)

A related-test row that would read `no_assertion` keeps that miss only when
its test body invokes no assertion-like macro. When the body invokes one that
ripr does not classify (the `assert`/`assert_*` name predicate the #7089
witness uses, without its import-alias spellings, read from comment- and
string-masked text; recognized std macros excluded), the row reads `assertion_admission_unproven`. The finding
gains one evidence line per such test. The line starts with "assertion-like
macro not read:" and names the test and the macro. strsim's
`assert_delta!(0.767, jaro("dixon", "dicksonx"), 0.001)`, whose body is
`if ($x - $y).abs() > $d { panic!(..) }`, is the motivating case.

Only the false absence claim is withdrawn. The rewrite runs after every
limit and gap decision of the Rust post-classify pass, so the refusal miss
never reads as an assertion ripr judged to the #7089 limit or a withhold gate.
This grants no oracle, strength, class or static limit, and the observe and
discriminate stage summaries keep their wording: unlike a #9981 forwarded callback or a returned QuickCheck
property, these rows never count toward replacing those summaries. A test with
no macro, a non-assertion macro (`vec!`, `println!`), or the spelling only in
a comment or string keeps `no_assertion`.

The macro must be invoked as code. A spelling inside another macro's input
(`stringify!(assert_near!(..))`) or inside a `macro_rules!` definition the
test never invokes keeps `no_assertion` (#15452). A test-local `macro_rules!`
wrapper that the test invokes as code (`macro_rules! check { () => {
assert_near!(..) } } check!();`) runs the check, so the row reads
`assertion_admission_unproven` and the line names the wrapped macro
(#15475). Every arm of the wrapper must run such a macro as code, by the
same rule, and the definition must still be live: one inside another
macro's input, one in a block that has ended, or one shadowed by a later
definition of the same name keeps `no_assertion`. So does a wrapper whose
body only stringifies the macro or compares an `assert_*` variable.

A statement-level call to a same-file wrapper with one expression-fragment
arm can also name an unproven row when the arm binds input values to plain
immutable locals and ends in a standard assertion using a bound operand
(#17945). The call must occur after the definition, directly in the test
body. A nested or unreachable call, a shadowed name or an assertion spelling
inside inert macro input supplies no such witness. This changes the missing
assertion report only.

## Fail-Closed Boundaries

- Never promote the finding because a custom assertion macro exists.
- Never infer assertion semantics from a generic `assert_*!(...)` name.
- Never emit a repair packet or receipt command for this limitation.
- Never claim the macro expands, reaches, covers, tests, exercises, or
  discriminates the changed behavior.
- Known assertion macros such as `assert_eq!` remain handled by the existing
  oracle extractor, not by this limitation.
- No-op or shadowed helpers and mismatched expected values gain no exposure
  credit from the nested-expected-macro rule. Under the proximity-oracle
  rule, a different owner in the assertion, a bound owner value, and an
  owner mentioned only inside an opaque nested macro retain the existing gap.

## Wire Format

| Field | Value |
|---|---|
| `classification` | `reachable_unrevealed`, or `weakly_exposed` under the proximity-oracle rule (#7089) |
| `static_limit_kind` | `rust_macro_wrapped_assertion_unresolved` |
| `related_tests` | preserved from direct reach classification |
| `static_limitation.analyzer_route` | `analysis/rust-macro-assertion-oracle` |

## Acceptance Examples

1. **Custom assertion macro**: `tests/it.rs` directly calls changed owner
   `inner`, then invokes `assert_result!(result, 7)`. RIPR keeps the finding
   `reachable_unrevealed`, emits
   `static_limit_kind: rust_macro_wrapped_assertion_unresolved`, surfaces the
   assertion macro under "Where to look" and "Limitation detail", and emits no
   repair packet.

   Fixture: `fixtures/rust_macro_wrapped_assertion_limitation/`.

2. **Known assertion macro**: `assert_eq!(result, 7)` remains handled by the
   existing Rust assertion extractor. The new limitation does not fire for
   built-in assertion macros.
3. **Proximity oracle beside an unread macro** (#7089): the only test calling
   changed owner `bulk` runs `assert_flag!(bulk(100), true)`; another test in
   the file asserts `assert!(needs_review(5000))`. RIPR keeps the finding
   `weakly_exposed` and emits
   `static_limit_kind: rust_macro_wrapped_assertion_unresolved`. With
   `let flag = bulk(100); assert_flag!(flag, true);` the gap stays.
   A same-file `macro_rules!` wrapper such as `check_eq!` that expands to
   `assert_eq!` takes the same limit when it does not expand exactly and the
   only other oracle is a proximity test (test:
   `crates/ripr/tests/local_macro_assertion_limit.rs`). A wrapper that does
   expand exactly (one arm, only `$x:expr` fragments, one assertion statement)
   is read as the assertion it stands for and credits like it (#10650;
   corpus: `idiom-assert-macro-wrapper`, `checkout-bulk-custom-assert-macro`,
   `spec0120-custom-assert-macro`, all `credited`). The `assert_flag!`
   shape above keeps its limit when the macro is not defined in the file or
   does not expand exactly. `strsim-sorensen-dice-equal` keeps its gap: its
   related-test window is truncated, so a hidden direct test's oracle cannot
   be ruled out.
   Corpus: `checkout-bulk-custom-assert-macro`. `strsim-sorensen-dice-equal`
   keeps its gap unless complete producer evidence rules out a hidden direct
   oracle and a retained direct macro witness satisfies every condition above.

## Required Evidence

- `StaticLimitKind::RustMacroWrappedAssertionUnresolved` in
  `crates/ripr-contract/src/domain/language.rs`.
- Rust adapter post-classification selection in
  `crates/ripr/src/analysis/language/rust/oracles.rs`.
- Unit guards for custom assertion macros and known assertion macro
  non-matches.
- Pure fixture golden for
  `fixtures/rust_macro_wrapped_assertion_limitation/`.
- Pure fixture golden for
  `fixtures/rust_tolerance_assertion_macro_limitation/`: a tolerance macro spelled
  like `approx::assert_relative_eq!` keeps the same named limitation with a
  numeric next step (#6645). The macro's spelling selects only that wording; it
  never classifies the macro, grades an oracle or earns credit.
- Pure fixture golden for
  `fixtures/rust_tolerance_ne_assertion_macro_limitation/`: an inequality tolerance
  macro (`assert_relative_ne!`) gets the opposite advice, because the assertion
  passes when the values differ by more than the tolerance (#6645).
- Provider assertion macro inventory, pinned by
  `crates/ripr/tests/assertion_contracts/rust_assertion_provider_macro_inventory.rs`. It records
  what ripr reads today and is not a statement of what is desirable:

  | Family | Forms | Oracle read | Limitation named |
  |---|---|---|---|
  | Presence or variant only | `claims::assert_some!`, `assert_ok!`, `assert_err!` | unknown / none | `rust_macro_wrapped_assertion_unresolved` |
  | Direct payload equality, boundary (`predicate`) probe | `claims::assert_some_eq!`, `assert_ok_eq!` | unknown / none | `rust_macro_wrapped_assertion_unresolved` |
  | Direct payload equality, changed `Ok(..)` / `Some(..)` tail (`return_value` probe) | `assert_ok_eq!(owner(..), 3)`, `assert_some_eq!(owner(..), 5)`, each under its own `use claims::..` import | exact value / strong | none (manifest-verified claims import and a literal expected operand, RIPR-SPEC-0197, #12304) |
  | Payload extraction, then a std assertion | `let v = assert_ok!(..); assert_eq!(v, ..)` | exact value / strong | none (the manifest-verified claims import path, #9619) |
  | Payload extraction, payload discarded | `let v = assert_ok!(..); let _ = v;` | relational / weak | none |
  | Tolerance equality | `approx::assert_relative_eq!`, `assert_abs_diff_eq!`, `assert_ulps_eq!`, `float_cmp::assert_approx_eq!` | unknown / none | `rust_macro_wrapped_assertion_unresolved` |
  | Tolerance inequality | `approx::assert_relative_ne!` | unknown / none | `rust_macro_wrapped_assertion_unresolved` |
  | Debug-only, pin the `assert_eq!` twin would credit | `debug_assert_eq!(owner(..), Ok(3))` | unknown / none | `rust_debug_assertion_profile_unresolved` (RIPR-SPEC-0240; the gap is withheld) |
  | Debug-only, pin the twin would not credit | `debug_assert_eq!` off the changed boundary | unknown / none | none named; the gap stays by design |
  | Local macro with a provider's name | `macro_rules! assert_some` | unknown / none | `rust_macro_wrapped_assertion_unresolved` |

  Only the payload-extraction chain and the direct payload equality forms on a
  changed `Ok(..)` / `Some(..)` tail earn credit; the equality forms are exact
  by the provider's contract, but a verified import and a literal expected
  operand are not enough alone: the invocation must also pass the owner-pin
  admission gates (RIPR-SPEC-0197), including being an unqualified
  invocation that starts its line, whose closing line holds nothing but the
  `;` and a comment, with the owner call as its first operand. The
  invocation may span lines (#12394). The tolerance forms do not earn credit,
  until the tolerance and the size of the change are both readable.
- Honesty corpus case expecting
  `rust_macro_wrapped_assertion_unresolved`, limitation detail,
  non-promotion, no verify command, no receipt command, and no repair packet.
- Output schema, static-limit documentation, spec index, doc-artifact ledger,
  LSP gap-artifact validation, and traceability entries updated.

## Test Mapping

- `crates/ripr/src/analysis/language/rust/oracles.rs::tests::macro_wrapped_assertion_limit_names_reachable_unobserved_assertion_macro`
- `crates/ripr/src/analysis/language/rust/oracles.rs::tests::macro_wrapped_assertion_limit_ignores_known_assertion_macros`
- `crates/ripr/src/analysis/language/rust/oracles.rs::tests::owner_scoped_assertion_scan_requires_an_owner_call_in_the_arguments`
- `crates/ripr/src/analysis/language/rust/oracles.rs::tests::weakly_exposed_limit_needs_a_complete_direct_window_and_a_proximity_oracle`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::an_owner_call_inside_an_unread_assertion_macro_names_the_macro_limit`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::an_unread_assertion_macro_without_the_owner_call_keeps_the_gap`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::a_direct_test_whose_own_boolean_assert_is_unadmitted_beside_a_custom_macro_is_named_not_credited`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::an_owner_call_quoted_by_stringify_keeps_the_gap`
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::a_trait_default_method_owner_keeps_the_gap`
- `crates/ripr-contract/src/domain/language.rs::tests::static_limit_kind_wire_strings_are_stable`
- `crates/ripr-contract/src/domain/language.rs::tests::static_limit_kind_describe_is_present_and_distinct`
- `crates/ripr/src/lsp/gap_artifacts.rs::tests::validation_accepts_rust_macro_wrapped_assertion_static_limit_kind`
- `fixtures/rust_macro_wrapped_assertion_limitation/expected/check.json`
- `fixtures/rust_tolerance_assertion_macro_limitation/expected/check.json`
- `crates/ripr/src/analysis/language/rust/oracles.rs::tests::a_tolerance_macro_gets_a_numeric_next_step_and_nothing_else_changes`
- `fixtures/rust_tolerance_ne_assertion_macro_limitation/expected/check.json`
- `crates/ripr/tests/assertion_contracts/rust_assertion_provider_macro_inventory.rs::provider_assertion_macro_inventory_matches_current_behavior`
- `fixtures/evidence-promotion-honesty-corpus/corpus.json` case
  `rust_macro_wrapped_assertion_named_limitation`
- `crates/ripr/tests/assertion_contracts/local_macro_assertion_expansion.rs`
- `crates/ripr/tests/assertion_contracts/unread_assertion_macro_row.rs`
- `crates/ripr/src/analysis/facts/test_helpers/tests/assertion_macros.rs::exactly_expandable_local_assertion_macro_earns_the_expanded_assertions_grade`
- `crates/ripr/src/analysis/facts/test_helpers/tests/assertion_macros.rs::local_assertion_macro_that_does_not_expand_exactly_stays_capped_at_unknown`
- `cargo xtask check-evidence-promotion-honesty`

## Implementation Mapping

| Component | Location |
|---|---|
| Static limit enum and text | `crates/ripr-contract/src/domain/language.rs` |
| Rust post-classification selection | `crates/ripr/src/analysis/language/rust/oracles.rs` |
| Unread-macro row miss (#15237) | `crates/ripr/src/analysis/language/rust/oracles.rs::name_unread_assertion_macro_rows` |
| LSP gap-artifact known-kind validation | `crates/ripr/src/lsp/gap_artifacts.rs` |
| Output contract docs | `docs/OUTPUT_SCHEMA.md` |
| Static limit docs | `docs/STATIC_LIMITS.md` |
| Pure fixture golden | `fixtures/rust_macro_wrapped_assertion_limitation/` |
| Pure fixture golden (tolerance macro wording) | `fixtures/rust_tolerance_assertion_macro_limitation/` |
| Pure fixture golden (inequality tolerance wording) | `fixtures/rust_tolerance_ne_assertion_macro_limitation/` |
| Provider macro inventory | `crates/ripr/tests/assertion_contracts/rust_assertion_provider_macro_inventory.rs` |
| Honesty corpus | `fixtures/evidence-promotion-honesty-corpus/corpus.json` |

## CI Proof

- `cargo test -p ripr macro_wrapped_assertion_limit`
- `cargo test -p ripr static_limit_kind`
- `cargo test -p ripr validation_accepts_rust_macro_wrapped_assertion_static_limit_kind`
- `cargo xtask fixtures rust_macro_wrapped_assertion_limitation`
- `cargo xtask fixtures rust_tolerance_assertion_macro_limitation`
- `cargo test -p ripr a_tolerance_macro_gets`
- `cargo xtask fixtures rust_tolerance_ne_assertion_macro_limitation`
- `cargo test -p ripr --test assertion_contracts assertion_contracts::rust_assertion_provider_macro_inventory::`
- `cargo xtask check-evidence-promotion-honesty`
- `cargo xtask goldens check`
- `cargo xtask check-output-contracts`
- `cargo xtask check-static-language`
- `cargo xtask check-spec-format`
- `cargo xtask check-spec-numbering`
- `cargo xtask check-traceability`
- `cargo fmt --check`

## Metrics

- Corpus invariant: custom assertion-macro observers emit
  `rust_macro_wrapped_assertion_unresolved`, disclose witness and limitation
  detail, and remain non-promoted at `reachable_unrevealed`.
- Known Rust assertion macros continue through the existing oracle extractor,
  not this limitation.

## Non-Goals

- General macro expansion.
- Macro-aware promotion.
- Custom assertion macro body inspection.
- Type-directed assertion helper resolution.
- Public API reach improvements.
- External pinned-corpus execution.
