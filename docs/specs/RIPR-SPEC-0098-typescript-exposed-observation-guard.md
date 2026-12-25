# RIPR-SPEC-0098: TypeScript Exposed Observation Guard

Status: accepted

Owner: product / swarm

Created: 2026-06-14

Linked issues:

- #1235
- #7514
- #20851
- #20988

Linked PRs:

- None yet

Support-tier impact:

- Narrows false-exposed over-claims for TypeScript preview findings where a
  strong oracle exists in the test body but the oracle's `observed_expression`
  does not flow from the changed sub-expression. Honesty improvement only
  (`exposed` â†’ `weakly_exposed`); language_status stays Preview; no tier change.
  Claim boundaries and tier labels remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- No new crates, binaries, dependencies, parsers, or LSP servers.
- Register this spec in `policy/doc-artifacts.toml`.
- No schema version bump. The `discriminate.summary` message for the
  unverified case changes text only (not a new JSON field).

## Problem

In `crates/ripr/src/analysis/language/typescript/classifier.rs`, the ONLY
gate to `ExposureClass::Exposed` was:

```
} else if strongest_strength >= OracleStrength::Strong.rank() {
    (ExposureClass::Exposed, ...)
```

This fires whenever the reaching test contains ANY strong oracle
(`toBe` / `toEqual` / `toStrictEqual` / exact-payload `toThrow`) ANYWHERE in
its body â€” with NO check that the strong oracle's `observed_expression` flows
from the CHANGED line.

A concrete repro:

- Changed line: `console.log("audit", amount * 9)` (SideEffect, value never escapes)
- Related test has two `toBe` assertions on the UNCHANGED return value
  (`expect(applyDiscount(100, 10)).toBe(90)`, `expect(applyDiscount(50, 10)).toBe(45)`)
- Result before fix: `class:"exposed"`, `discriminate:"yes"` â€” a false claim

The TypeScript path has no analog of Rust's `decision.rs` gate
(Exposed requires propagate==Yes). Without an observation guard, any test
that contains strong oracles for OTHER values promotes a SideEffect or
non-escaping call to Exposed regardless of whether those oracles witness
the changed expression.

## Behavior

### Observation guard scope

The guard applies to SideEffect and CallDeletion (effect branch) and to
ReturnValue and FieldConstruction (value branch). Predicate, MatchArm,
ErrorPath and StaticUnknown always pass. The value branch passes when a
strong family-matching assertion's observed expression references the
owner or a changed token, or is a bare local whose first initializer
does. Today the reference test is a substring match; RIPR-SPEC-0243
rule 6 proposes whole-identifier matching, and rule 7 states the alias
case.
This paragraph was corrected on 2026-10-04 (see Later Amendment).

### Observation guard logic (SideEffect / CallDeletion only)

When the strongest related-test oracle satisfies the Strong threshold
(`rank >= 5`), the classifier checks whether the observation is confirmed:

The confirmation decision keys on **`oracle_kind`**, which the live oracle
extractor (`oracle.rs`) always populates, rather than on `observed_expression`,
which is optional metadata. A strong assertion confirms the observation
(stays Exposed) when ANY of:
1. Its `oracle_kind` is `MockExpectation | Snapshot | WholeObjectEquality`
   (effect-shape observer â€” confirms the call side effect unconditionally).
2. Its `observed_expression` is present and contains a changed identifier token
   (length > 3, alphanumeric/underscore only) from the changed sub-expression.
3. Its `observed_expression` is present and does NOT contain the owner name
   or an admitted named/default import local of that free-function owner
   (i.e. it is asserting something other than the owner return value â€” may be a
   closure-local side-effect variable, a mock result, or side channel).

RIPR-SPEC-0243's observation guard defines the import identity checks for
rule 3, including mixed direct/aliased calls and method exclusions (#7514).
This remains a raw substring check; it does not grant new credit by masking
comments or matching only whole identifiers.

**Fail-closed default (#1235 hardening)**: confirmation must be affirmatively
established by one of the rules above. If no strong assertion qualifies â€” i.e.
the only strong oracles are value-shaped (`ExactValue` / `ExactErrorVariant`)
observing the owner return value, OR no `observed_expression` metadata is
available to prove a side-channel â€” the guard returns
`observation_confirmed = false` and the finding is downgraded.

This is the exact false-positive pattern: the only strong assertions visible
in the test body are `expect(ownerFn(...)).toBe(...)` calls asserting the
UNCHANGED return value, while the changed SideEffect line (`console.log(...)`)
has no direct observer.

**Why not fail-open on missing `observed_expression`** (#1235): an earlier
revision returned `confirmed` when no strong assertion carried
`observed_expression` ("can't tell what's observed â†’ assume observed â†’
exposed"). That is precisely the over-claim this guard exists to kill, and it
is unsafe because `observed_expression` is optional. Absence of proof is not
proof of observation, so the missing-metadata case now downgrades. Effect
observers are still credited because they are detected from `oracle_kind`
alone, independent of `observed_expression`.

### Constant written to a local inside a loop branch (#20851)

A changed assignment of a constant to a local of the owner, in an `if`,
`switch` or `try` that itself sits inside a loop of the owner, is not
`exposed` just because an exact assertion reads the owner's result. The
result depends on an iteration that takes the branch, on later writes of the
local and on what the local controls, and none of that is read. In
micromatch/picomatch `lib/scan.js`, 18 such edits read `exposed` while the
package's own exact assertions pass on the edited code.

1. Every target of the assignment (a chain `a = b.c = true` has two) is a
   name the owner declares with `let`, `const` or `var` at its own level, or
   a member of one. A parameter, `this`, an outer name, or a name that a
   nested function also binds is outside this rule.
2. The value is a literal, a signed or negated literal, `undefined`, or an
   array or object literal built only of those. A computed value or a
   compound assignment is outside this rule.
3. The credit stays when the result can only come from the write: every
   `return` of the owner is that bare local, the assignment is its only write
   after a literal initial value, and an exact assertion on the owner's whole
   result expects a scalar other than that initial value.
   A test local declared once from that call (`const r = scan(..)`), never
   rewritten or passed on, counts as the result (#20988).
4. The credit also stays when an exact assertion with a literal expected side
   passes on only one version of the owner, run on the literal inputs of the
   test (RIPR-SPEC-0243, #21049). The run may take a loop here.
5. When the run shows that every tested input gives the same result on both
   versions, the finding is `weakly_exposed` and names such an input.
6. When the versions cannot be run (the owner keeps a `Map`, the test builds
   its input), the finding is `static_unknown`: the assertion may well depend
   on the write, as in es-toolkit `xorBy`, so no gap is claimed.

No repair packet is offered in either case.

This rule sees only the tests that call the owner. When a test with an
assertion also reaches the owner through an exported caller, the finding reads
`static_unknown` instead (RIPR-SPEC-0243, tested callers, #21048).

### Downgraded arm

When the observation guard FAILS for a SideEffect / CallDeletion probe,
the finding is downgraded to `WeaklyExposed` with:

- `reach: yes`, `observe: weak`, `discriminate: weak`
- A named limitation in `missing`:
  `propagation_unknown: changed value sinks to a non-escaping call effect
  (<expr>); all strong assertions observe the owner return value, not this
  call effect; propagation unknown`
- `discriminate_summary` changes from "changed behavior is discriminated"
  to: "strong oracle found but no assertion's observed_expression flows from
  the changed sub-expression; observation_unverified â€” discriminate unknown"
- `confidence`: 0.4 (same as other WeaklyExposed findings; no new constant)

### Token rule

Identifier tokens are extracted by splitting on any character that is not
ASCII alphanumeric or underscore, then keeping only segments of length > 3.
This excludes short qualifiers and operator sub-strings while retaining
meaningful variable names.

### What does NOT change

- `language_status` stays `Preview`.
- This guard leaves `infect` and `propagate` unchanged. RIPR-SPEC-0243
  separately describes the direct comparison evidence for #11034.
- Class may ONLY move `exposed` â†’ `weakly_exposed`. NEVER to `no_static_path`.
- Forbidden output vocabulary (`killed`, `survived`, `untested`, `proven`,
  `adequate`) is not used.
- No new JSON fields; no schema version bump.
- ReturnValue and FieldConstruction use the value branch
  (RIPR-SPEC-0243); Predicate, MatchArm and ErrorPath always pass.

## Required Evidence

Unit tests (in `crates/ripr/src/analysis/language/typescript/tests.rs`):

1. `ts_swallowed_console_log_exposed_downgrade` â€” repro: changed
   `console.log("audit", amount*9)` (SideEffect, non-escaping), two strong
   `toBe` on the UNCHANGED return value (`observed_expression` contains owner
   name `applyDiscount`). MUST produce `class:weakly_exposed`,
   `propagation_unknown` in missing, `discriminate != yes`.

2. `ts_returnvalue_genuinely_observed_control` â€” owner return arithmetic
   changed (`return amount - 12`, ReturnValue family), test
   `expect(applyDiscount(100,100)).toBe(90)` with
   `observed_expression = "applyDiscount(100,100)"`. MUST STAY `class:exposed`,
   `discriminate:yes`. This verifies the guard does not apply to ReturnValue
   (non-effect) families. Explicit assertion so future tightening that
   accidentally breaks ReturnValue probes fails here.

3. `ts_sibling_assertion_non_owner_prevents_downgrade` â€” a SideEffect where
   one strong assertion contains the owner name AND a second strong assertion
   does NOT contain the owner name (`observed_expression: "sideEffectLog"`).
   Since not ALL observed_expressions contain the owner name, the guard treats
   the second assertion as a potential side-effect observer â†’ MUST stay
   `class:exposed` (conservative: no downgrade when any assertion might
   observe the effect).

4. `ts_field_construction_observed_control` â€” a FieldConstruction change
   (`timeout: 5000,`) with a strong `toEqual` assertion. MUST stay
   `class:exposed` (guard is not applied to FieldConstruction family).

5. `ts_swallowed_console_log_downgrade_live_extractor` (#1235) â€” LIVE-pipeline
   regression guard. Source and test text are parsed by the REAL
   `extract_owners` / `extract_tests` (so assertions carry whatever
   `observed_expression` the live extractor produces, not a hand-set field).
   A swallowed `console.log` observed only by value-shaped `toBe` on the owner
   return value MUST downgrade to `weakly_exposed` with `propagation_unknown`.
   Fails if the guard ever regresses to a fail-OPEN keyed on
   `observed_expression` population.

6. `ts_side_effect_observed_by_mock_expectation_stays_exposed` (#1235) â€” a
   SideEffect observed by `toHaveBeenCalledWith` (`oracle_kind:
   MockExpectation`, `observed_expression: None`). The decision rests on
   `oracle_kind` alone, so it MUST stay `class:exposed`, `discriminate:yes`.
   Protects the effect-observer path from the fail-closed downgrade.

No new golden fixtures are required for this change (the guard operates on
already-extracted oracle metadata; no JSON schema changes).

## Non-Goals

- The `typescript_flow_sink_for` â†’ `FlowSinkKind::Unknown` sink-honesty half
  (#1235 follow-up): the guard reads `observed_expression`, not sink-Unknown,
  so the repro is fixed without the sink half. Note it in a follow-up issue.
- Type inference or tsc integration to resolve whether a value flows to an
  assertion at runtime.
- Changing the TypeScript support tier (stays PREVIEW, advisory-only).
- Emitting actionable repair packets from TypeScript preview findings.
- Adding a JSON schema version bump.
- Upgrading `infect` or `propagate` based on this guard alone.

## Acceptance Examples

1. Before and after (a swallowed side effect must not stay exposed).
   Before the guard:

   ```
   changed:  console.log("audit", amount * 9);   // SideEffect
   related:  expect(applyDiscount(100, 10)).toBe(90);  // observed_expression = "applyDiscount(100, 10)"
             expect(applyDiscount(50, 10)).toBe(45);   // observed_expression = "applyDiscount(50, 10)"
   result:   class: exposed  â† WRONG
   ```

   After the guard:

   ```
   changed:  console.log("audit", amount * 9);
   result:   class: weakly_exposed
             missing: propagation_unknown: changed value sinks to a non-escaping call effect ...
             discriminate: weak
   ```

2. Control 1 (must not over-correct: ReturnValue owner observation):

   ```
   changed:  return amount - 12;   // ReturnValue: value branch applies
   related:  expect(applyDiscount(100, 100)).toBe(90);  // observed_expression = "applyDiscount(100, 100)"
   result:   class: exposed  â† CORRECT (observed expression names the owner)
             discriminate: yes
   ```

3. Control 2 (must not over-correct: non-owner assertion prevents downgrade):

   ```
   changed:  console.log("audit", amount * 9);   // SideEffect â€” guard applied
   related:  expect(applyDiscount(100, 10)).toBe(90);   // has owner name â†’ owner-return-value assertion
             expect(sideEffectLog).toBe(true);           // no owner name â†’ potential effect observer
   result:   class: exposed  â† CORRECT (conservative: sideEffectLog might be observing the side effect)
   ```

## Test Mapping

- `crates/ripr/src/analysis/language/typescript/tests.rs::tests::ts_swallowed_console_log_exposed_downgrade`
- `crates/ripr/src/analysis/language/typescript/tests.rs::tests::ts_returnvalue_genuinely_observed_control`
- `crates/ripr/src/analysis/language/typescript/tests.rs::tests::ts_sibling_assertion_non_owner_prevents_downgrade`
- `crates/ripr/src/analysis/language/typescript/tests.rs::tests::ts_field_construction_observed_control`
- `crates/ripr/src/analysis/language/typescript/tests/loop_local_write_tests.rs`
- `fixtures/typescript_loop_local_constant_write` and
  `fixtures/typescript_loop_local_constant_write_returned`

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/classifier.rs` â€” `ts_changed_value_is_observed`, `ts_observation_guard_limitation`, updated class-decision arm, moved `flow_sink` computation, updated `discriminate_summary`

## Later Amendment

RIPR-SPEC-0243 (2026-10-04) corrects the guard scope in place above. The
code also guards ReturnValue and FieldConstruction through a value branch,
which credits an owner reference, a changed token, or a one-hop local
initializer; the original text said value families were not guarded.
RIPR-SPEC-0243 owns the value-branch matching rules. The two value-family
metric names are kept for traceability; their descriptions now state the
value-branch behavior.

## Metrics

- `ts_exposed_observation_guard_downgrades_to_weakly_exposed` â€” console.log repro now weakly_exposed
- `ts_returnvalue_non_effect_family_bypasses_guard`: a ReturnValue owner
  observation stays exposed under the value branch
- `ts_non_owner_assertion_prevents_downgrade` â€” non-owner assertion in test body prevents downgrade
- `ts_field_construction_non_effect_family_bypasses_guard`: a
  FieldConstruction owner observation stays exposed under the value branch
