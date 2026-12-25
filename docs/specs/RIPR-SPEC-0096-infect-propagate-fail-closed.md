# RIPR-SPEC-0096: INFECT/PROPAGATE Fail-Closed (Parts A, B, C)

Status: proposed

Owner: product / swarm

Created: 2026-06-13

Linked proposal:

- None

Linked ADRs:

- None

Linked plan:

- None

Linked issues:

- #1219 — INFECT/PROPAGATE stages fail-open → exposed inflation

Linked PRs:

- None yet

Support-tier impact:

- Narrows false-actables from `exposed` to `infection_unknown` or
  `propagation_unknown` for three provably-non-observable patterns:
  wildcard discards (`let _ = …`), swallowed call-chain tails (`.ok();`,
  `drop(…)`), and stdout macros (`println!`/`eprintln!`).
  Tier governance and tier labels for "Rust static exposure loop" remain
  unchanged (see [SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md)).
  This is a honesty improvement: fewer false-actionable findings.

Policy impact:

- No new crates, binaries, dependencies, parsers, or LSP servers.
- Register this spec in `policy/doc-artifacts.toml`.
- No schema version bump (no new JSON output fields; existing
  `infection_unknown` / `propagation_unknown` classifications already
  exist in the schema).

## Problem

Three sub-cases where `infection.rs` and `flow.rs` emit `Yes` (→ `exposed`)
when they provably cannot observe the changed behavior:

### A — Wildcard discard (INFECT)

`infection.rs:80-94` `_ =>` catch-all returns `StageState::Yes` on bare
test-presence when the probe expression is a wildcard-discard binding
(`let _ = ...`).  A discarded value cannot infect any sink.

### B — Swallowed call-chain tail (PROPAGATE)

`flow.rs:75-82` (`SideEffect|CallDeletion` else branch) falls through to
`effect_sink_kind` for `let _ = f()`, `f().ok();`, `drop(f())` — none of
which propagate the value to an observable boundary.

### C — Non-escaping effect sinks: stdout macros and local receivers (PROPAGATE)

`flow.rs:17-29` scores `Yes` for `sink.kind != Unknown`, so:
- `println!`/`eprintln!` (not a static-observable boundary; `log::`/
  `tracing::` are capturable and kept as `LogMessage`).
- `.push/.insert/.write` on a provably function-local-dropped receiver.
- Trait-object receivers (`&dyn`/`Box<dyn`): dispatch target unknown.

### D (deferred)

Confidence aggregation in `decision.rs` (part D of #1219) is a calibration
concern; it is tracked separately and not addressed in this PR.

## Behavior

### A — INFECT: wildcard discard → `infection_unknown`

When the expression starts with the tokens `let`, `_` and either `=` or
`:`, the infection and flow stages recognize the same wildcard discard.
Rust lexical whitespace can vary, so both `let _=value` and
`let _ : Ty = value` qualify. For a discard, the infection stage returns
`StageEvidence { state: Unknown, confidence: Low, summary: "Changed value
is bound to a discard pattern; it cannot infect a sink" }`.

Named bindings (`let _name = …`, `let result = …`) are NOT affected —
they may be used downstream and remain `Yes`.

### B — PROPAGATE: swallowed tail → `FlowSinkKind::Unknown`

`value_is_swallowed(text)` matches the call-chain TAIL:

- `let _ = <expr>` — wildcard-discard binding
- trailing `.ok();` — Result→Option conversion and drop
- `drop(…)` wrapper — explicit discard
- `= ();` — unit assignment

NOT: a loose `contains(".ok(")` — `x.ok().map(f)` is not swallowed.

When `value_is_swallowed` fires in the `SideEffect|CallDeletion` else
branch, emit `FlowSinkKind::Unknown`.  `propagation_evidence` already
filters `kind != Unknown` → `propagation_unknown`.

### C — PROPAGATE: non-escaping sinks → `FlowSinkKind::Unknown`

`is_non_escaping_effect(text, owner_fn)` covers three sub-cases:

1. `println!(…)` / `eprintln!(…)` — stdout macros route to
   `FlowSinkKind::Unknown`.  `log::` / `tracing::` are NOT matched;
   they stay as `LogMessage`.
2. `.push/.insert/.write` on a provably function-local-dropped receiver:
   receiver is not `self`, has a `let [mut] <recv> = …` binding in
   `owner_fn.body`, and no subsequent `return <recv>` / `self.<f> = <recv>`.
3. `&dyn` / `Box<dyn` trait-object receiver — dispatch target is opaque.

Preserve sink-KIND labeling (display); gate only the propagate STATE on
escape.

## Non-Goals

- Part D: confidence aggregation (deferred to follow-up PR).
- Phase 2 of A: `dominated_by_earlier_unconditional_terminator` and
  `clobbered_before_read` (deferred; these require deeper AST analysis).
- Changing `decision.rs`, `reveal.rs`, or output renderers.
- Schema version bump.

## Acceptance Examples

1. A, wildcard discard, must downgrade. Probe family `call_deletion`,
   expression `let _ = compute_fee(amount * 9);`, test
   `assert_eq!(process(42), 42);`. Before the fix: `exposed` / confidence 1.0.
   After: `infection_unknown` / confidence 0.74.
2. A, named binding, must stay exposed. Probe family `call_deletion`,
   expression `let result = helper(amount * 9);`, test
   `assert_eq!(score(10), 10);`. The named binding is returned unmodified, so
   evaluating the initializer under that assertion yields `exposed`
   (`classify/binding_return_flow.rs`). A rebound, shadowed, partially used,
   or transformed return, a preceding early exit, a foreign same-name import
   of the owner, or a renamed binding stays unread.
3. [abstain] B, swallowed tail, must downgrade. Probe family `call_deletion`,
   expression `self.persist(amount * 9).ok();`, test
   `assert_eq!(ledger.balance(), 145);`. Before the fix: `exposed` /
   confidence 1.0. After: `propagation_unknown` / confidence 0.87.
4. B, returned call, must stay. Probe family `side_effect` / `call_deletion`,
   expression `return self.persist(amount * 9);`, test
   `assert!(ledger.apply(5).is_ok());`. Before and after the fix:
   `weakly_exposed` / confidence N (unchanged: the return is not swallowed).
5. C, stdout macro, must downgrade. Probe family `side_effect`, expression
   `println!("amount is {}", amount * 9);`, test `report(5);` (smoke only).
   Before the fix: `exposed` / confidence N. After: `propagation_unknown` /
   confidence N.
6. C, log macro, must stay. Probe family `side_effect`, expression
   `log::info!("amount is {}", amount * 9);`, test `report(5);` (smoke only).
   Before and after the fix: `reachable_unrevealed` / propagation yes
   (unchanged: `log::` is capturable).

## Required Evidence

### A — Wildcard discard

- `fixtures/infect_wildcard_discard`: `let _ = compute_fee(amount * 9)` +
  strong test → must produce `infection_unknown`.
- `fixtures/infect_value_returned` (control): `let result = helper(…)`
  used in `result + 1` → must stay `exposed`.

### B — Swallowed tail

- `fixtures/propagate_swallowed_ok`: `self.persist(amount * 9).ok();` +
  strong test → must produce `propagation_unknown`.
- `fixtures/propagate_value_returned` (control): `return self.persist(…)`
  → must stay `exposed`/`weakly_exposed` (not `propagation_unknown`).

### C — Stdout macro / log

- `fixtures/propagate_stdout_macro`: `println!(…)` → must produce
  `propagation_unknown`.
- `fixtures/propagate_log_message` (control): `log::info!(…)` → must NOT
  produce `propagation_unknown` (should be `reachable_unrevealed` or
  `exposed` depending on oracle strength).

## Inputs

- A diff touching a `SideEffect`, `CallDeletion`, or `ReturnValue` probe
  whose expression matches one of the provably-non-observable patterns.

## Outputs

- `infection_unknown` (severity: warning) for wildcard-discard probes.
- `propagation_unknown` (severity: note) for swallowed-tail or
  non-escaping-effect probes.
- No new JSON fields; `infection_unknown` / `propagation_unknown` already
  exist in `schema_version: "0.2"`.

## Test Mapping

- `crates/ripr/src/analysis/classify/infection/tests.rs::wildcard_discard_is_infection_unknown_even_with_related_tests`
- `crates/ripr/src/analysis/classify/infection/tests.rs::typed_wildcard_discard_is_infection_unknown`
- `crates/ripr/src/analysis/classify/infection/tests.rs::named_binding_is_not_a_discard_stays_yes`
- `crates/ripr/src/analysis/classify/infection/tests.rs::return_value_read_into_tail_stays_exposed`
- `crates/ripr/src/analysis/classify/flow/tests.rs::swallowed_ok_tail_yields_unknown_sink`
- `crates/ripr/src/analysis/classify/flow/tests.rs::wildcard_discard_binding_yields_unknown_sink`
- `crates/ripr/src/analysis/classify/flow/tests.rs::drop_wrapper_yields_unknown_sink`
- `crates/ripr/src/analysis/classify/flow/tests.rs::returned_call_is_not_swallowed_stays_return_value`
- `crates/ripr/src/analysis/classify/flow/tests.rs::chained_ok_map_is_not_swallowed`
- `crates/ripr/src/analysis/classify/flow/tests.rs::println_macro_yields_unknown_sink`
- `crates/ripr/src/analysis/classify/flow/tests.rs::eprintln_macro_yields_unknown_sink`
- `crates/ripr/src/analysis/classify/flow/tests.rs::log_info_macro_stays_log_message_not_downgraded`
- `crates/ripr/src/analysis/classify/flow/tests.rs::local_vec_push_yields_unknown_sink`
- `crates/ripr/src/analysis/classify/flow/tests.rs::self_field_push_stays_state_write_not_downgraded`
- `fixtures/infect_wildcard_discard`
- `fixtures/infect_value_returned`
- `fixtures/propagate_swallowed_ok`
- `fixtures/propagate_value_returned`
- `fixtures/propagate_stdout_macro`
- `fixtures/propagate_log_message`

One of several changed lines of a function (#21212): when the diff writes more
than one new line of code in the owner's body, and the only thing the finding
could say is `No strong discriminator was detected`, a strong exact assertion on
the whole outcome makes the line `infection_unknown` instead of
`weakly_exposed`. The whole outcome is the owner call's own result
(`assert_eq!(squeeze(rows), ..)`), or the object a `&mut self` owner changed,
compared whole or handed whole to one call after the owner ran
(`assert_eq!(items_of(&rows), ..)`). The finding names that test and credits
nothing. The line stays `weakly_exposed` when it is a changed condition (also a
guard in a `match` arm), an error path, a deliberate failure or an `unsafe`
line, when it runs only behind a condition (in an `if`, `else`, `match` arm or
closure; an arm on a literal such a test names is entered), when it is in a
loop (unless the loop goes over one parameter in full and the test passes a
literal with at least one element or character for it), when it was edited in
place, when the assertion reads only a part, and when the result was first stored in a local.

- `crates/ripr/tests/rust_rewritten_owner.rs::a_line_ripr_cannot_read_beside_a_whole_check_is_unknown`
- `crates/ripr/tests/rust_rewritten_owner.rs::a_concrete_gap_stays_a_gap`
- `crates/ripr/tests/rust_rewritten_owner.rs::a_new_guard_and_a_new_error_arm_stay_gaps`

The shared wildcard predicate has three direct controls.

- `crates/ripr/src/analysis/classify/text/wildcard/tests.rs::accepts_wildcard_discards_across_whitespace_shapes`
- `crates/ripr/src/analysis/classify/text/wildcard/tests.rs::rejects_named_bindings_and_non_binding_wildcards`
- `crates/ripr/src/analysis/classify/text/wildcard/tests.rs::whitespace_is_the_rust_lexical_set_not_general_unicode`

## Implementation Mapping

- `crates/ripr/src/analysis/classify/text/wildcard.rs` owns the shared
  `is_wildcard_discard_binding` predicate for infection and flow.

- `crates/ripr/src/analysis/classify/infection.rs` — `is_wildcard_discard`
  + guard in `_ =>` arm.
- `crates/ripr/src/analysis/classify/flow.rs` — `value_is_swallowed`,
  `is_non_escaping_effect`, `is_stdout_macro`, `has_trait_object_receiver`,
  `collection_receiver`, `is_function_local_dropped_receiver`,
  `looks_like_field_store_of`.

- `crates/ripr/src/analysis/language/rust/rewritten_owner.rs` finds the
  assertion on the whole outcome and refuses the concrete gaps (#21212).

## CI Proof

- `cargo xtask fixtures infect_wildcard_discard`
- `cargo xtask fixtures infect_value_returned`
- `cargo xtask fixtures propagate_swallowed_ok`
- `cargo xtask fixtures propagate_value_returned`
- `cargo xtask fixtures propagate_stdout_macro`
- `cargo xtask fixtures propagate_log_message`
- `cargo xtask goldens check`
- `cargo test -p ripr`

## Metrics

- `wildcard_discard_downgrades_to_infection_unknown`: fixture
  `infect_wildcard_discard` produces `infection_unknown` for
  `let _ = compute_fee(amount * 9)` (validated by fixtures runner).
- `swallowed_ok_downgrades_to_propagation_unknown`: fixture
  `propagate_swallowed_ok` produces `propagation_unknown` for
  `self.persist(amount * 9).ok()` (validated by fixtures runner).
- `stdout_macro_downgrades_to_propagation_unknown`: fixture
  `propagate_stdout_macro` produces `propagation_unknown` for
  `println!(…)` (validated by fixtures runner).

## Failure Modes

- The wildcard check covers typed discards. It leaves tuple destructuring
  (`let (_, b) = …`) to the remaining rules because the code may use `b`.
- B: Only exact tail patterns are matched; compound chains (e.g.
  `.ok().unwrap()`) fall through to `Yes` (fail-open). Intentional.
- C: Local-receiver detection uses string matching on owner body; it can
  miss complex patterns (closures, nested functions). Intentional — we
  only downgrade what we can prove.
- D (deferred): Confidence aggregation still sums states without reading
  per-stage confidence. Tracked in #1219 part D.
