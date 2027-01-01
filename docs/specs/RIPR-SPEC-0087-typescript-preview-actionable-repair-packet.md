# RIPR-SPEC-0087: TypeScript preview→actionable repair-packet contract (0085 §PR7)

Status: proposed

Owner: product / swarm

Created: 2026-06-12

Linked proposal:

- None yet

Linked ADRs:

- ADR 0008 — Rust-native `oxc` parser adoption for the TypeScript adapter

Linked plan:

- `docs/IMPLEMENTATION_CAMPAIGNS.md` — TypeScript evidence-adapter wave

Linked specs:

- RIPR-SPEC-0085 — TypeScript Evidence Adapter Contract. **This spec is PR 7
  of the 0085 campaign.** It depends on the producers landed by §PR4
  (named-limitation taxonomy / `static_limit.rs`), §PR5 (oracle metadata /
  `oracle.rs`, `types.rs`), and §PR6 (ownership-resolution limitations /
  `related_tests.rs`). It is the *only* slice of 0085 that flips a TypeScript
  finding from `repair_packet_ready: false` to `true`.

Linked PRs:

- #1151 — behavior-preserving decomposition of `typescript.rs`

Support-tier impact:

- **No tier change. TypeScript stays `preview`.** Flipping
  `repair_packet_ready: true` for a *complete-contract* finding does not
  promote the language. The flipped finding still carries
  `authority_boundary: "preview_advisory_only"` and
  `language_status: "preview"`; it is *delegatable* but never *gate
  authority*. Promotion to a higher support tier still requires dogfood
  evidence plus a TypeScript route-quality slice, governed by
  [support tiers](../status/SUPPORT_TIERS.md).
- The contract is fail-closed by construction, inheriting 0085's invariant:
  an analysis produces exactly one of a **complete bounded repair packet** or
  a **named limitation**. PR 7 only adds the final transition for the
  complete case. When in doubt, the rule is **UNDER-emit (stay preview) over
  OVER-emit (flip actionable)**.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`, the spec index
  (`docs/specs/README.md`), and `.ripr/traceability.toml`.
- No new crates, binaries, dependencies, parsers, runtime executors, or LSP
  servers. No public-API symbol additions; `repair_packet_ready` already
  exists in the `preview_actionability` JSON shape and is documented in
  `docs/OUTPUT_SCHEMA.md`.
- This is an **additive, documented behavior change** to an existing JSON
  field's *value distribution*, not a schema change. `schema_version` does
  **not** bump (boolean field value flips for one new condition; no field is
  added or removed from the wire shape).

---

## Problem

Today every TypeScript/JavaScript preview finding is emitted with
`repair_packet_ready: false`. The producers landed in §PR4–§PR6 already
extract the evidence facts the Rust agent-packet contract requires — related
test owner/file, oracle shape, a framework-aware `verify_command`, raw
evidence refs, and confidence — but the value of `repair_packet_ready` is
**hardcoded `false`** at `crates/ripr/src/output/preview_actionability.rs:63`.
There is no code path that flips it true.

The result is that even a TypeScript finding that has *everything the Rust
packet needs* is presented as advisory-only and cannot be safely delegated.
Conversely, the absence of a flip is currently the *only* thing protecting us
from over-emitting: the moment a flip exists, every over-emit failure mode in
the §PR7 adversary audit becomes live.

PR 7 must close exactly one gap: allow a TypeScript finding whose repair
packet is **provably complete, evidence-backed, and non-dynamic** to flip
`repair_packet_ready: true` — and *nothing else* — by **reusing the same
completeness validator the Rust packet uses**, never a parallel TypeScript
path.

### Non-goals

- No new language promotion. Preview stays preview.
- No new oracle, owner, framework, or discriminator producer beyond the four
  packet-completion fields named in §3. PR 7 is a *projection + gate* slice,
  not an evidence-extraction slice.
- No mutation execution, no runtime confirmation, no coverage.
- No second validator. If the Rust validator and the TypeScript flip ever
  disagree about completeness, that is a bug in this spec's implementation.
- No flip for static-limit, already-observed, missing-context,
  ambiguous-related-test, or missing-target-shape findings. Only the
  `incomplete_repair_packet` category is eligible to *become*
  `complete_repair_packet`.

---

## Behavior

For a TypeScript/JavaScript preview finding, `repair_packet_ready` flips from
`false` to `true` if and only if:

1. All G-A through G-H preconditions hold (see §1.2).
2. A `GapRecord` projected from the finding passes the shared
   `validate_agent_gap_record_packet` validator (see §1.1).

When flipped:

- `actionability_category` becomes `"complete_repair_packet"`.
- `gap_state` becomes `"actionable"`.
- `missing_actionability_fields` is cleared to `[]`.
- `authority_boundary` stays `"preview_advisory_only"` (no language promotion).

In every other case — static limit, dynamic oracle, heuristic relation, missing
context, no verify command, cross-language bridge — the finding stays preview
with a **named** reason surfaced in `actionability_category` or
`why_not_actionable`. There is no silent non-actionable path.

## Required Evidence

- A TypeScript finding that satisfies G-A–G-H: category
  `incomplete_repair_packet`, non-dynamic concrete oracle,
  import-aware/owner-call related test, discoverable `verify_command` from
  `package.json`, non-empty `missing_discriminators`, and no boundary or
  effect-observer target refusal.
- A `GapRecord` projected by `typescript_gap_record_for` carrying all six
  fields validated by `validate_agent_gap_record_packet`: `projection_eligibility`,
  `repair_route`, `verification_commands`, `repairability`, `allowed_edit_surface`,
  `receipt_command`.
- A `receipt_command` in the canonical RIPR-SPEC-0079 form
  `ripr receipt write --gap <canonical_gap_id> --verify-command <verify_command>
  --status not_run --out target/ripr/receipts/<gap_slug>.json`, built by the
  shared receipt-write owner (no external provider, no fabricated command, never
  `ripr outcome`).
- A `canonical_gap_id` of the form `gap:typescript:<family>:<fp8>`, with path
  normalized `\`→`/`.
- Behavioral fixtures for the complete case (flips) and one per each of the
  F1–F16 failure families (stays non-actionable, reason named).

## Non-Goals

- No new language promotion. Preview stays `preview_advisory_only`.
- No new oracle, owner, framework, or discriminator producer beyond the four
  packet-completion fields named in §3. This is a projection + gate slice,
  not an evidence-extraction slice.
- No mutation execution, no runtime confirmation, no coverage.
- No second validator. The flip calls `validate_agent_gap_record_packet`
  exclusively; any parallel TypeScript completeness check is a bug.
- No flip for static-limit, already-observed, missing-context,
  ambiguous-related-test, or missing-target-shape findings. Only
  `incomplete_repair_packet` is eligible to become `complete_repair_packet`.

---

## 1. The actionability gate (exact flip condition)

### 1.1 Single authority: reuse `validate_agent_gap_record_packet`

A TypeScript finding flips `repair_packet_ready: true` **iff** a `GapRecord`
projected from that finding passes the *existing, shared* Rust completeness
validator:

```
crates/ripr/src/output/agent_seam_packets.rs::validate_agent_gap_record_packet
```

PR 7 **must not** introduce a parallel TypeScript validator, mirror, or
inline re-implementation. The TypeScript path builds a `GapRecord` from
preview evidence and calls the *same* `validate_agent_gap_record_packet`. If
it returns `Ok(())`, the finding is complete; otherwise it stays preview.
This is the load-bearing architectural constraint of the spec.

The shared validator enforces (verbatim, `agent_seam_packets.rs:839–871`):

1. `record.projection_eligibility["agent_packet"]` present **and**
   `projection_eligible(record, "agent_packet") == true`.
2. `record.repair_route` is `Some(_)`.
3. `record.verification_commands` is non-empty and every legacy display is
   non-whitespace after trimming.
4. `record.repairability == "repairable"` **OR**
   `route.route_kind == "InspectStaticLimit"`.
5. `allowed_edit_surface_for_gap_route(route)` returns a non-empty `Vec`.
6. `record.receipt_command` is `Some(non-whitespace-after-trimming)`.

### 1.2 TypeScript-specific preconditions BEFORE the validator (fail-closed)

G-A through G-F guard projection into a `GapRecord`. If any fails, the
finding stays preview with its current non-actionable category from
`typescript_actionability_for`
(`crates/ripr/src/analysis/language/typescript/actionability.rs`). G-G and G-H
check the projected target: a refusal retains the diagnostic record with
`agent_packet` ineligible and a named reason. The shared validator consumes
that ineligibility and remains the sole packet-readiness authority.

- **G-A. Category is `incomplete_repair_packet`.** Only the terminal
  `incomplete_repair_packet` branch (actionability.rs:152) is eligible. Every
  earlier branch (`static_limitation`, `strong_oracle_observed`,
  `missing_context`, `ambiguous_related_test`, `missing_target_shape`) stays
  preview by construction — those branches assert evidence is *missing*, and
  PR 7 does not touch them.
- **G-B. `language_status == Preview` and `language ∈ {TypeScript,
  JavaScript}`.** Inherited from `preview_actionability_for` (the function is
  a no-op for other languages).
- **G-C. Non-dynamic oracle.** The borrowed assertion's
  `expected_value_or_variant` is `Some(concrete literal)` and
  `has_dynamic_matcher_arg == false` (§PR5 oracle metadata, `types.rs`,
  `oracle.rs:575`). A finding whose only oracle is dynamic
  (`expect(x).toBe(someVar)`, snapshot, `toBeDefined`) is **not** eligible —
  it routes to `missing_target_shape`, which stays preview.
  Two error-path exceptions apply to a bare `toThrow()` / `toThrowError()`
  test, which carries no expected value. When the missing discriminator names
  a specific thrown class (#12953), the target is `toThrow(<Class>)`. A bare
  `.rejects.toThrow()` / `.rejects.toThrowError()` test waits for a promise
  rejection, so its emitted target keeps that form as
  `await expect(<call>).rejects.toThrow(<Class>)`; a synchronous bare throw
  control keeps `expect(<thunk>).toThrow(<Class>)` (#20219). When it
  names the generic `Error` with a literal message (#13827), the target is
  `toThrow('<message>')`, but only when all of these hold:
  - the changed line is exactly `throw new Error('<message>')`, with that one
    literal as the whole argument;
  - the message is plain text (letters, digits, spaces, `_ - , . :`, at most
    120 characters) containing a word of at least three letters;
  - the analyzer emits `typescript_error_message_pin: <message>`. It does so
    only at the owner's sole throw site, and only when the old side cannot
    satisfy the same substring check: a pure addition, or an old message that
    does not contain the new one, thrown as a built-in error class with no
    other call on the old line. Every removed line of the file that could
    have thrown (a `throw`, `reject`, `Promise` or any call other than a pure
    `Math` method) must be the changed throw's own paired old line.

  A lookup key, ternary, `||` fallback, concatenation, shortened message,
  moved or inlined throw, other removed throw, replaced user error class or
  factory, second throw site, or a test that reaches the owner only through
  an exported wrapper gets no packet. Such a packet also carries a stop condition
  for a test that reaches a different `throw`.

  A bare check cannot pin a class the old error already matched (#22005).
  For example, when `Q extends P`, changing `new Q('bad')` to `new P('bad')`
  leaves `toThrow(P)` green. For the same class or a named base in the same
  file, prefer the new literal message only if it distinguishes the two
  throws. This requires one replaced line, a direct call, a single throw
  site, and a built-in error or empty local subclasses that inherit its
  constructor. The old literal must exclude the new text as a substring.
  The message limits above still apply. Otherwise no packet is offered.
  The rule applies to synchronous throws and awaited rejections.

  A third exception adds a class to a test that already checks the message
  (#22006). `toThrow('<text>')` passes whatever class is thrown, so a change
  from `new RangeError(m)` to `new TypeError(m)` leaves it green. The target is
  `toThrow(<Class>)` on that test's own call, when the analyzer emits
  `typescript_error_class_pin: <Class>`. It does so only when all of these hold:
  - the change swaps one built-in error class for another, neither inherits
    from the other, and the message stays the same;
  - no other line of the owner changed, so the call runs the same `throw` on
    both sides, and the direct-call rule above holds;
  - every related error assertion is a bare `toThrow()` or a `toThrow('<text>')`,
    at least one is the latter, and each of those makes a call that certainly
    runs the changed `throw`;
  - neither file binds a name that hides either built-in class, and no removed
    line of the owner's file suggests that the owner's name or a class meant
    something else before;
  - where a test reaches the owner through another module, every other changed
    module exports only functions, classes and literals written there, or
    takes in nothing: `export const area = strict` may have been another
    function before;
  - the same change deletes no TypeScript or JavaScript file, renames no file,
    and edits no symbolic link and no file that can redirect an import (such
    as `tsconfig*.json`, `*.config.*`, or a `package.json` line other than a
    version); every changed file was read, so none is outside `--path`, marked
    as generated or skipped for another reason. A change outside `--root`, or
    to a file that such a configuration file imports, is not seen;
  - a second assertion fits after the check in each of those tests: its file
    does not count assertions (`expect.assertions`), the test holds no
    `return`, and a rejection check is awaited where it stands.

  Whether a call runs the `throw` is worked out, not guessed from the text,
  because a helper, a wrapper or a stub can fail with the same message. The
  observed expression is one plain call of the owner, whose arguments are
  literals, names or functions. The owner is a function of its module. Its
  first statements are guards (`if`) that ripr can decide on those literals:
  comparisons, `typeof`, `!`, `&&`, `||`, `??`, `.length` of text or an array,
  `Number.isInteger`, `isFinite`, `isNaN` and `Array.isArray`. Any other
  statement or value before the `throw` refuses. So does an error whose message
  calls something, turns an object or an unread argument into text, or reads a
  name of the module that is no literal constant.

  The packet keeps the message check: a stop condition asks for a second
  assertion, not a replacement.
- **Import through an index file (#22006).** A test that imports the owner under
  its own name from a module that hands it on unchanged (`export * from
  "./area"`) completes a repair as a direct import does. It does not when the
  check names no thrown error and its test waits for a promise (`await`,
  `.resolves`, `.rejects`, `.then(`), because the repair would compare the
  promise, or holds a `return`, because nothing after it runs.
- **G-D. Oracle-eligible, token-aware relation.**
  `has_oracle_eligible_relation == true` — the related test is linked by
  owner-call / import-aware / receiver-aware evidence, not heuristic-only.
  Heuristic-only relations route to `ambiguous_related_test` (preview).
- **G-E. Non-empty `missing_discriminators` resolved.** A safe target
  discriminator/observer shape is named (the `missing_target_shape` guard at
  actionability.rs:128 has already passed).
- **G-F. No unresolved cross-language oracle visibility / test target.** Bun
  cross-language bridge verdicts that emit
  `route_cross_language_oracle_visibility_limitation`
  (`typescript/bun_bridge.rs`) are *named limitations*; such findings stay
  preview.

- **G-G. Boundary target shape (#4105, #4215).** The projected assertion
  shape must hit the missing boundary discriminator. An observed call input
  that provably misses it, or a named-constant boundary the discriminator text
  alone cannot resolve, fails the packet closed with a boundary placeholder —
  unless the analysis side emitted `typescript_boundary_input` evidence for
  exactly that comparison (read-only positional parameter; integer literal or
  single immutable top-level integer `const` whose other occurrences are all
  plain reads). Then the shape is the observed call with that argument set to
  the boundary value, the observed call stays as stop-condition context, and
  the shared validator decides as for any other packet.
  A keyword boundary (`value == null`, #21888) is judged only through
  `typescript_boundary_keyword` evidence: an observed `null`, `true`, `false`,
  decimal integer or fraction, quoted string without an escape, `{}` or `[]` at
  that position that is strictly equal to neither the keyword nor the literal it
  replaced fails the packet closed with a boundary placeholder. The call is the
  one the shape would repeat, so `!ser("c")`, `ser("c") === false`, `ser("c")!`
  and `ser("c") as T` are judged by `ser("c")`. Not decided: `undefined`, which a
  default may replace, an argument that is left out, any other spelling of a
  value (`NaN`, `1.0`, a template, `[1]`), a call with type
  arguments, and an edit of the operator.
  An edit that only makes an equality strict or loose (#20481) carries
  `typescript_boundary_strictness` evidence. The packet then fails closed with a
  boundary placeholder: no observed call is repeated, because even one that
  passes the named input may leave before the comparison.
  A plain-identifier boundary (`amount == threshold`, #4759) is judged only
  through `typescript_boundary_parameters` evidence naming both sides: the
  observed integer-literal arguments at those positions decide hit or miss,
  and a missed equality boundary is derived by giving the receiver the
  boundary's argument (`discount(50, 100)` becomes `discount(100, 100)`).
  The TypeScript parser says where each argument of the observed call starts and
  ends (`area(/a,b/, 2)` has two). No call is derived from one with a spread or
  an escape.
  Without that evidence, or without literal arguments at both positions, the
  packet fails closed with the boundary placeholder.
  A result held in a local (`const r = area(2, 3); expect(r).toBe(1)`, #22152,
  #22166) is judged by the call that the analysis side states in
  `typescript_oracle_local_call`, by all the rules of this item. `expect(r)` stays the
  shape only where that call is shown to meet the missing check. That takes a
  boundary fact that names the argument the comparison reads, and a literal
  there. Any other input (a text, a fraction, a member, a spread, a name, or a
  literal that may belong to another parameter) may miss it, and `expect(r)` would then repeat the test's own
  assertion, so the packet fails closed. A missing check on the result
  (`return value == 7`) is about no input and keeps `expect(r)`,
  unless the changed value has a comparison in it (`return value == (w <= 10)`; a shift
  or a type argument counts as one), or the
  test, or the one that holds `r`, has an exact check already. A boundary
  call is derived from it (`expect(area(10, 3))`) only where
  `typescript_repair_file_binding` says the packet's test file binds the name
  to the owner once and, for another test of the file, the call holds only
  literals and no `await`; `expect(r)` itself is never asked of another test.
  Otherwise the packet fails closed with the boundary placeholder. So
  it does where the local holds anything but one whole owner call, where the test
  binds a name of that call twice, or writes to it or to a member of it between the
  call and the assertion or in a function inside the test (a change through a
  method, through another name or in a function outside the test is not seen), and where the
  test waits through `.resolves` or `.rejects`.
  A dotted member-path boundary (`pricingConfig.discountThreshold`,
  `DiscountTier.Volume`, #9107) is a mutable property or enum member that this
  projection never resolves, so it fails closed with the same placeholder. A
  member path opposite a literal or constant is the receiver, not the
  boundary, and keeps its previous verdict.
  A compared local the owner computes itself (`typescript_boundary_local`
  evidence, #20482) also fails closed with the placeholder: an argument equal
  to the boundary literal is not shown to reach the comparison
  (`const half = ms / 2; if (half >= 3600000)` under `f(3_600_000)`).
  So does a parameter of a function inside the owner
  (`typescript_boundary_inner_parameter` evidence, #23009).
  So does an input beside a changed operator that has no boundary-input fact
  (`typescript_boundary_unconfirmed` evidence, #22276).
  An edit that makes the limit itself throw (`n > 50` to `n >= 50` before a
  `throw`, `typescript_boundary_throws` evidence, #21886) asks for that throw:
  `expect(() => load(50)).toThrow("too big")`, spelled for the related test's
  assertion library. It names the literal message of a built-in error, else the
  thrown class, else nothing.

- **G-H. Refused strong effect observer (#7514).** For `SideEffect` and
  `CallDeletion`, a selected strong oracle whose typed observation state is
  not `Yes` cannot supply the repair assertion shape. Static evidence does not
  establish that repeating or strengthening that assertion would observe the
  changed effect. Retain the diagnostic gap record without an assertion shape, mark
  its `agent_packet` projection ineligible, and let the shared validator
  report that an effect-observing assertion is needed. This does not change
  weaker-oracle strengthening, other probe families, or classification.

- **G-I. Room for one more assertion (#22152).** Outside `ErrorPath`, in the
  test the packet targets, an assertion that is itself returned (`return expect(area(2, 3)).toBe(1);`), or
  a test that states its number of assertions (`expect.assertions(1)`, also in a
  `beforeEach` around it or in a function of the file that either calls by plain name, or `t.plan(1)` where the assertion is one of `t`'s
  own), fails the packet closed: a line added after the first never
  runs, and in the second it turns the test red. The analysis side states this in
  `typescript_oracle_second_check`. `expect.hasAssertions()`, a block inside
  the returned value, and a test that is one expression (`() => expect(...)`,
  which takes braces for a second line) leave room. A table row, or a check that a shared function
  makes, is not placed in the file, so there any such `beforeEach` of the file
  fails the packet closed.

If G-A through G-I all hold, the finding has *exactly* the evidence the Rust
packet requires except the four projection fields named in §3. PR 7 produces
those four fields, builds the `GapRecord`, and calls the shared validator.

The suggested assertion compares the way the related test does (#20864). Beside
a structural, partial or type check (`toEqual`, `toMatchObject`, `toHaveProperty`,
`toHaveLength`, `toContain`, `toBeInstanceOf`, `deepEqual`, `t.like`,
`to.deep.equal`), and where the changed line returns or builds a non-primitive
value—`return {`/`return [` (including a field line of a multi-line literal),
`return new …`, or `Array.`/`Object.` factory calls—and the suggestion compares
the owner's call or a test local, it is the library's structural equality,
because `toBe` fails for every array or object literal. Beside
`toBeInstanceOf` (or chai `instanceof`), the same structural form applies even
when the changed line is only `return local` or another ambiguous expression,
because `instanceof` never passes for a primitive. A structural matcher given a plain primitive literal
(`toEqual(3)`) keeps `toBe`, except in Chai, whose `equal` rejects `NaN`.
Clearly primitive one-line returns (`return n + 2`, `return "ok"`) keep `toBe`.
A string or number beside a partial check (`toContain`) gets the structural
form too, which compares primitives by value. The loose `assert.deepEqual` becomes
`deepStrictEqual`. Not covered: `toEqual` does not see a key whose value is
`undefined`.

### 1.3 Result of the gate

- Validator `Ok(())` **and** G-A–G-I hold ⇒ set
  `repair_packet_ready: true`, set `actionability_category:
  "complete_repair_packet"`, set `gap_state: "actionable"`, clear
  `missing_actionability_fields` to `[]`. `authority_boundary` stays
  `"preview_advisory_only"`.
- Validator `Err(reason)` ⇒ finding stays preview. The validator's `reason`
  string is surfaced in `why_not_actionable` so the missing field is named.
  `repair_packet_ready` stays `false`. `actionability_category` stays
  `incomplete_repair_packet` (or downgrades per the named missing field).

There is no third outcome.

---

## 2. Where the flip is implemented

`crates/ripr/src/output/preview_actionability.rs` computes readiness from
the projected record. The TypeScript branch uses the shared validator.

```rust
let packet = typescript_gap_record_for(finding); // §3 projection, returns Option<GapRecord>
let repair_packet_ready = packet
    .as_ref()
    .is_some_and(|record| validate_agent_gap_record_packet(record).is_ok());
```

`typescript_gap_record_for` returns `None` whenever a pre-projection guard
(G-A–G-F) fails. G-G/G-H refusals retain an ineligible diagnostic `GapRecord`;
the shared validator rejects it. Both paths keep `repair_packet_ready: false`.
The flip is opt-in per finding; the false case requires no positive proof.

The projection lives in `output/typescript_packet_projection.rs` and is consumed by
`output/preview_actionability.rs`; the *validator* it calls is the existing
shared function in `output/agent_seam_packets.rs`. No new module.

---

## 3. Required fields: existing producers vs. new producers

The Rust gap-record packet requires the fields below. PR 7 must wire each to
a **real** producer. No fabricated fields. Status is grounded in the §PR2–§PR6
producer audit.

### 3.1 Already satisfied (reuse, do not re-produce)

| Packet field | Producer (existing) | Evidence fact |
| --- | --- | --- |
| `repair_route.target_file` / `related_test` | `typescript/related_tests.rs` | `TypeScriptTest.file`, ranked by `sort_related_candidates()` |
| `repair_route.assertion_shape` / observer shape | `typescript/oracle.rs` | `TypeScriptAssertion` (matcher, oracle_kind, oracle_strength, observed_expression, expected_value_or_variant) |
| `verification_commands` / `verify_command` | `typescript/package.rs` | `verify_command_for_discovery()` (jest/vitest/bun/node --test, runner-aware) emitted as `typescript_verify_command` |
| `evidence_ids` / `raw_evidence_refs` | `typescript/actionability.rs` | `typescript_raw_evidence_ref()` (file, line, kind, source_id, owner) |
| `confidence` | `typescript/oracle.rs`, `package.rs` | `oracle_confidence` + `typescript_package_confidence` |
| `anchor.{file,line,owner}` | `typescript/related_tests.rs`, owner inference | probe location + `TypeScriptOwner.name` |

### 3.2 NEW producers PR 7 must add (each REAL, none fabricated)

| Packet field | Why missing today | Producer PR 7 adds | Real basis (no fabrication) |
| --- | --- | --- | --- |
| `receipt_command` | validator rejects on empty (§1.1 cond. 6); actionability.rs lists it missing at lines 96/119/142/168 | NOT a new TS producer — the shared `preview_receipt_write_command(record)` (gap_decision_ledger.rs), which calls the RIPR-SPEC-0079 owner `output::receipt_write::receipt_write_command` to emit `ripr receipt write --gap <canonical_gap_id> --verify-command <verify_command> --status not_run --out target/ripr/receipts/<gap_slug>.json` | RIPR-SPEC-0079 `canonical_receipt_command` field rule; the gap ledger synthesizes the same string for the same record, so the packet and the ledger agree — no new external command, no provider call, never `ripr outcome` |
| `must_not_change` | actionability.rs lists missing at line 168 | `typescript_must_not_change(language_status)` returning the **same** constant boundary list the Rust packet uses, **including** the preview-language clause | Reuses `gap_record_packet_do_not_do` semantics; for preview it MUST include "Do not treat preview-language evidence as gate authority." |
| `allowed_edit_surface` | actionability.rs lists missing at lines 97/120/143/169 | NOT a new TS producer — derived by the **shared** `allowed_edit_surface_for_gap_route(route)` from `repair_route.target_file`/`related_test` | Reuses the existing shared function (agent_seam_packets.rs:906); PR 7 only ensures the projected `repair_route` carries a tokenizable test file so the shared fn returns non-empty |
| `canonical_gap_id` | no TS producer; actionability.rs lists missing at line 162 | `typescript_canonical_gap_id(finding)` = content-addressed `gap:typescript:<probe_family>:<fp8>` derived from the existing content-addressed finding id | MUST normalize `\`→`/` before hashing (per content-addressed-ids learning) so Windows-blessed goldens match Linux CI; reuses the finding's existing SHA-256 fp8, no new hash domain |

`repair_kind` / `route.route_kind`: derived by the shared `task_for_gap_route`
mapping from the projected `repair_route.route_kind`. PR 7 sets
`route_kind` from the resolved discriminator (G-E): a missing
boundary/value/error assertion ⇒ `AddBoundaryAssertion` /
`AddValueAssertion` / `AddErrorDiscriminator` consistent with the Rust route
taxonomy. No new TS-only route kind is invented.

`repairability` must be set to `"repairable"` only when G-C–G-E hold (a
concrete assertion can be written); otherwise the projection returns `None`.

---

## 4. Fail-closed invariants (from the §PR7 over-emit audit)

For **every** over-emit failure mode, the finding stays preview or becomes a
**named** limitation — never silently actionable. Each invariant below is a
guard that MUST hold for the flip; failing it ⇒ `repair_packet_ready: false`.

| # | Failure mode (over-emit) | Fail-closed invariant | Enforcement |
| --- | --- | --- | --- |
| F1 | Dynamic/non-literal oracle borrowed as proof | `expected_value_or_variant.is_some() && !has_dynamic_matcher_arg` | G-C; else `missing_target_shape` (preview) |
| F2 | Snapshot / `toMatchSnapshot` / `toBeDefined` treated as exact | oracle_kind ∈ exact set only; snapshot/loose kinds excluded | G-C; oracle.rs metadata |
| F3 | Heuristic-only related test borrowed | `has_oracle_eligible_relation == true` | G-D; else `ambiguous_related_test` (preview) |
| F4 | Cross-package / monorepo test that doesn't exercise the owner | related test resolved same-package; workspace_root filtered before ranking | related_tests.rs ownership filter; else `missing_context` (preview) |
| F5 | Guessed/templated `verify_command` | command produced by `verify_command_for_discovery()` from real framework/runner discovery; the complete legacy verification list is non-empty and every display is non-whitespace after trimming | validator cond. 3; package.rs |
| F6 | Missing receipt ⇒ unrecordable repair | `receipt_command` is present and non-whitespace after trimming | validator cond. 6 (§1.1); §3.2 |
| F7 | Receipt delegates to external provider or names a movement command | receipt is the canonical `ripr receipt write …` invocation only (RIPR-SPEC-0079); never `ripr outcome`; reject any `curl`/`http`/provider-name pattern | the shared receipt-write owner constructs the command; operator values pass through the shared bash encoder (`shell_arg`) |
| F8 | Implicit / unbounded edit surface | `allowed_edit_surface_for_gap_route(route)` non-empty AND tokenizes to a single test file | validator cond. 5 (shared fn) |
| F9 | Edit surface points at production (not test) file | route.target_file is the *test* file; production file lands in `forbidden_files` | `forbidden_files_for_gap_record` (shared) |
| F10 | Static limit buried, flip taken anyway | static_limit short-circuits to `static_limitation` BEFORE oracle/relation checks | actionability.rs:51 early return; G-A excludes it |
| F11 | Unresolved cross-language oracle visibility | bridge limitation routes to named limitation, never actionable | G-F; bun_bridge.rs |
| F12 | Already-observed (strong oracle) re-emitted as a gap | `Exposed` ⇒ `strong_oracle_observed`, empty missing_fields, no packet | actionability.rs:65; G-A excludes it |
| F13 | Line-keyed / non-content-addressed `canonical_gap_id` | id is `gap:typescript:<family>:<fp8>` from content-addressed finding id; path normalized `\`→`/` | §3.2; content-addressed-ids invariant |
| F14 | Preview evidence presented as gate authority | `authority_boundary == "preview_advisory_only"` even when flipped; `must_not_change` includes preview clause | §1.3; §3.2 `must_not_change` |
| F15 | Projection-eligibility override / bypass | `projection_eligibility["agent_packet"].eligible == true` required | validator cond. 1 (§1.1) |
| F16 | Confidence-only flip | confidence is a ranking signal, never the flip decider; flip requires the full validator + G-A–G-H | §1; confidence not in gate predicate |

Any invariant that cannot be proven for a finding ⇒ the finding stays preview.
The validator's `Err` reason is surfaced in `why_not_actionable` so the named
missing field is visible to the operator.

---

## 5. Fixtures

One COMPLETE-contract fixture that flips actionable, plus one fixture per
failure family that stays NON-actionable. All live under `fixtures/` with
input diff + expected output, run by `cargo xtask fixtures` and checked by
`cargo xtask goldens check`.

### 5.1 Complete-contract (flips `repair_packet_ready: true`)

- **`ts_repair_packet_complete`** — a diff changing a boundary condition in a
  TS owner (`applyDiscount`, `if (amount >= threshold)`), with:
  a same-package Jest/Vitest test importing and calling the owner
  (token-aware relation, G-D); an exact oracle `expect(applyDiscount(100,
  100)).toBe(90)` with concrete `expected_value_or_variant` (G-C); a
  discoverable `package.json` yielding a real `verify_command` (F5); a named
  missing boundary discriminator (G-E).
  Expected output: `repair_packet_ready: true`,
  `actionability_category: "complete_repair_packet"`,
  `gap_state: "actionable"`, `missing_actionability_fields: []`,
  `authority_boundary: "preview_advisory_only"`,
  `must_not_change` includes the preview clause,
  `canonical_gap_id` matches `gap:typescript:.*:[0-9a-f]{8}`,
  `receipt_command` is a canonical `ripr receipt write --gap … --status not_run
  --out target/ripr/receipts/…` string (RIPR-SPEC-0079), never `ripr outcome`,
  `allowed_edit_surface` = the single test file,
  `forbidden_files` includes the production file.

### 5.2 Stay-non-actionable (one per failure family)

| Fixture | Models | Expected (stays preview) |
| --- | --- | --- |
| `ts_dynamic_oracle` | F1/F2 | `repair_packet_ready: false`, category `missing_target_shape` |
| `ts_heuristic_relation` | F3 | false, category `ambiguous_related_test` |
| `ts_cross_package_test` | F4 | false, category `missing_context` |
| `ts_no_verify_command` | F5 | false, validator reason in `why_not_actionable` |
| `ts_static_limit` | F10 | false, gap_state `static_limitation` (named) |
| `ts_cross_language_bridge_limit` | F11 | false, named cross-language limitation |
| `ts_already_observed` | F12 | false, category `strong_oracle_observed` |

Each non-actionable fixture must assert `repair_packet_ready: false` and that
the reason it stays preview is **named** (a category and/or validator reason),
not silent.

---

## 6. Additive / golden expectations

- **Most existing TS findings stay `false`.** The flip is gated on G-A–G-H +
  the shared validator, which the overwhelming majority of preview findings
  fail (dynamic oracles, heuristic relations, missing receipts). Existing
  golden expectations for `repair_packet_ready` remain `false` and must NOT
  drift.
- **Exactly the genuinely-complete case flips.** Only fixtures that satisfy
  the full contract (e.g. `ts_repair_packet_complete`) change from `false` to
  `true`. This is an **intended, documented behavior change**, recorded via
  `cargo xtask goldens bless ts_repair_packet_complete --reason
  "RIPR-SPEC-0087 §PR7: complete TS repair packet now actionable"` — it is
  NOT drift.
- **No schema bump.** `repair_packet_ready` is an existing boolean in the
  `preview_actionability` JSON object (preview_actionability.rs:79;
  `docs/OUTPUT_SCHEMA.md`). Only its *value* changes for the new complete
  case. `schema_version` is unchanged. `docs/OUTPUT_SCHEMA.md` is updated to
  document the flip condition and the new `complete_repair_packet` category
  value (additive enum value, not a shape change).
- **Goldens loop coverage.** The repo-exposure JSON output path produces zero
  drift (no TS preview findings flip there); the `check --diff --json` golden
  for the complete fixture is the single intended diff.
- Update `docs/OUTPUT_SCHEMA.md`, `docs/CAPABILITY_MATRIX.md` (TypeScript
  actionability row), and `docs/LEARNINGS.md` (the "flip reuses the Rust
  validator, never a parallel path" rule).

---

## 7. Verification bar

### 7.1 Full local gate list (must pass before PR)

```
cargo fmt --check
cargo check --workspace --all-targets
RUSTFLAGS="-D warnings" cargo build -p xtask -p ripr   # CI lib-only -D warnings mirror
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo doc --workspace --no-deps
cargo xtask fixtures
cargo xtask goldens check
cargo xtask check-static-language        # 'actionable' is NOT a banned static-output word; 'killed/survived/proven/adequate' MUST NOT appear
cargo xtask check-output-contracts
cargo xtask check-no-panic-family
cargo xtask check-allow-attributes
cargo xtask check-architecture           # validator stays in output/, projection in analysis/typescript/
cargo xtask check-public-api             # no new public symbols
cargo xtask check-traceability           # RIPR-SPEC-0087 → tests → code mapped
cargo xtask check-doc-index
cargo xtask check-spec-format
cargo xtask check-capabilities
cargo xtask precommit
cargo xtask check-pr
```

CI gate (`routed-rust.yml`) must be green; the only required check is
**"Ripr Rust Small Result"**. Because this PR touches Rust production code, it
is NOT docs-only and runs the full routed-rust lane (it will not be skipped by
`detect-docs-only`/`docs-gate`).

### 7.2 Static-language note

`actionable` / `complete_repair_packet` / `repair_packet_ready` are allowed
vocabulary (they are packet-readiness terms, not mutation verdicts).
`check-static-language` must still pass: the forbidden words
`killed`/`survived`/`untested`/`proven`/`adequate` MUST NOT appear in any new
output string, fixture expectation, or evidence line.

### 7.3 Behavioral repro (RUN the commands, do not grep)

```bash
# Complete case IS actionable:
cargo run -p ripr -- check --diff fixtures/ts_repair_packet_complete/input.diff --json \
  | jq '.findings[] | select(.language=="typescript") | .preview_actionability.repair_packet_ready'
# MUST print: true   (exactly one finding)

cargo run -p ripr -- check --diff fixtures/ts_repair_packet_complete/input.diff --json \
  | jq -r '.findings[] | .preview_actionability | "\(.actionability_category) \(.authority_boundary)"'
# MUST print: complete_repair_packet preview_advisory_only

# Every incomplete case is NOT actionable:
for f in ts_dynamic_oracle ts_heuristic_relation ts_cross_package_test \
         ts_no_verify_command ts_static_limit ts_cross_language_bridge_limit \
         ts_already_observed; do
  cargo run -p ripr -- check --diff fixtures/$f/input.diff --json \
    | jq -e '[.findings[].preview_actionability.repair_packet_ready] | all(. == false)' >/dev/null \
    && echo "$f: NOT actionable (correct)" || echo "$f: OVER-EMIT BUG"
done
# MUST print "NOT actionable (correct)" for every fixture
```

The behavioral bar is a hard AND: the complete case prints `true` and the
`complete_repair_packet`/`preview_advisory_only` pair, and *every* incomplete
case prints all-`false`. A single over-emit fails the spec.

### 7.4 Validator-parity test (the architectural assertion)

A unit test must construct the `GapRecord` the TS projection emits for the
complete fixture and assert `validate_agent_gap_record_packet(&record) ==
Ok(())`, and for each incomplete fixture assert it returns the expected `Err`
reason. This proves the flip is driven by the *shared* validator and not a
parallel TS path — if someone later forks the logic, this test breaks.

---

## 8. Producer-owned repair-packet authority (issue #2028, scoped amendment)

§1.1 made `validate_agent_gap_record_packet` the single completeness authority
for the GapRecord-shaped flip. This amendment extends the same
one-authority rule to the Rust `ClassifiedSeam`-shaped decision and to the
editor surfaces that consume it.

### 8.1 Single authority for the safe-for-repair-packet flip

`crates/ripr/src/analysis/repair_route.rs::repair_packet_eligibility` (with
its derived `is_safe_for_repair_packet`) is the single producer-owned
authority for whether a classified Rust seam is safe to hand to a
targeted-test repair packet. It conjoins, in a fixed fail-closed order:
headline-eligible class, resolved cross-language oracle visibility, resolved
cross-language test target, and producer route readiness; every ineligible
state carries a typed `RepairPacketIneligibility` reason. Consumers
**must not** hand-conjoin `repair_projection_ready`,
`repair_route_readiness`, class checks, or the cross-language helpers into a
parallel flip. A consumer that needs readiness-only gating (not the full
flip) reads `repair_packet_eligibility(entry).readiness` — it does not call
readiness internals directly.

### 8.2 Consumer routing

- **LSP seam code actions** (`lsp/actions.rs`): the targeted-test-brief
  action is gated on the authority's `eligible()` flip plus editor content
  availability (a concrete assertion template or related test). The
  cross-language early-out consumes the authority's
  `cross_language_test_target_unresolved` helper directly.
- **LSP gap code actions**: ledger-gap cross-language suppression consumes
  the producer-emitted category string
  (`CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY`); the LSP does not re-derive
  the predicate — no `ClassifiedSeam` exists for ledger gaps.
- **Actionable-gaps packet JSON**: the render-field contract
  (`canonical_gap_id`, `repair_kind`, `verify_command`, `receipt_command`,
  `must_not_change`, `allowed_edit_surface`, `raw_evidence_refs`) exists
  exactly once, in
  `lsp/gap_artifacts.rs::require_actionable_packet_render_fields`. The ingest
  boundary (`validate_actionable_gaps`) and the command-time repair-packet
  renderer (`lsp/backend.rs`) both call it; neither re-walks packet fields.
  The GapRecord arm keeps §1.1's `validate_agent_gap_record_packet`; no
  second authority is invented for JSON shapes.
- **Gate repair route** (`output/gate/repair_route.rs`): the 12-field
  completeness predicate is a route-rendering completeness check over
  `GateCandidate` facts, not the flip; it stays, documented as such.

### 8.3 Coupling guard

`cargo xtask check-architecture` fails when production code outside
`analysis/repair_route.rs` calls `repair_projection_ready` or
`repair_route_readiness` directly. Declared compatibility exemptions:
`output/evidence_record.rs` (the PR 1 re-export site for the cross-language
helpers, which renders readiness into evidence records) and `cli/rerun.rs`
(targeted-rerun parity diffs producer readiness structs). New consumers route
through the authority or add an explicit, justified exemption. The
pre-authority `repair_projection_ready` convenience wrapper was removed when
migrating its last consumer (the LSP seam brief action) to the authority; the
guard also blocks its reintroduction.

### 8.4 Behavior boundary

The migration is behavior-preserving with one documented, fail-closed
exception: the LSP targeted-test-brief action previously lacked the
cross-language *oracle-visibility* conjunct, so a seam with an
external-language related test but a resolved Rust-side target could be
offered a brief while its evidence record named the oracle-visibility
limitation. Routing through the authority withholds the brief in that case —
withhold-only, never additive — consistent with this spec's UNDER-emit rule.
No new user-facing text is introduced at withheld sites that do not already
explain themselves.

---

## Acceptance criteria

1. `repair_packet_ready` flips `true` for the complete fixture and **only**
   when `validate_agent_gap_record_packet` returns `Ok(())` on a `GapRecord`
   projected from a TypeScript finding satisfying G-A–G-H.
2. No parallel/mirror TypeScript completeness validator exists; the flip
   calls `agent_seam_packets::validate_agent_gap_record_packet`.
3. The four new producers (`receipt_command`, `must_not_change`,
   `canonical_gap_id`, and a tokenizable `repair_route` feeding the shared
   `allowed_edit_surface_for_gap_route`) are real and grounded in §3.2.
4. Every F1–F16 over-emit mode keeps the finding preview or named-limitation.
5. Fixtures: one flips, seven stay non-actionable, each with a named reason.
6. Goldens: only the complete fixture's golden changes (blessed with reason);
   `schema_version` unchanged; no other drift.
7. Full §7.1 gate list and §7.3 behavioral repro pass; §7.4 parity test
   passes.

---

## Acceptance Examples

### Complete repair packet (flips `repair_packet_ready: true`)

```text
input:  TypeScript owner applyDiscount, predicate change (> → >=),
        direct import-aware related test with concrete literal oracle
        toBeGreaterThan(50), discoverable package.json (jest/npm),
        named missing discriminator (amount == threshold)
output: repair_packet_ready: true
        actionability_category: complete_repair_packet
        gap_state: actionable
        missing_actionability_fields: []
        authority_boundary: preview_advisory_only
```

### Dynamic oracle (stays non-actionable, F1/F2)

```text
input:  related test uses expect(result).toBe(expected) where expected is a variable
output: repair_packet_ready: false
        actionability_category: strong_oracle_observed (oracle_strength Strong → Exposed)
```

### Heuristic relation only (stays non-actionable, F3)

```text
input:  related test references the owner only as a value (no owner call), so
        only a heuristic same-stem proximity relation links it
output: repair_packet_ready: false
        actionability_category: ambiguous_related_test
```

### No test context (stays non-actionable, F4)

```text
input:  no related test found for the changed owner
output: repair_packet_ready: false
        actionability_category: missing_context
```

### No verify command (stays non-actionable, F5)

```text
input:  no package.json present → no typescript_verify_command evidence
output: repair_packet_ready: false
        actionability_category: incomplete_repair_packet
        (projection returns None — no verify command)
```

### Static limit (stays non-actionable, F10)

```text
input:  changed line uses computed member invocation handlers[key]()
output: repair_packet_ready: false
        actionability_category: dynamic_dispatch
        gap_state: static_limitation
```

### Cross-language bridge / mock limit (stays non-actionable, F11)

```text
input:  test file uses vi.mock() → mocked_module static limit
output: repair_packet_ready: false
        actionability_category: mocked_module
        gap_state: static_limitation
```

### Already-observed strong oracle (stays non-actionable, F12)

```text
input:  related test uses toBe(true) with oracle_strength Strong
output: repair_packet_ready: false
        actionability_category: strong_oracle_observed
        gap_state: already_observed
```

## Test Mapping

- `crates/ripr/src/output/typescript_packet_projection/tests.rs::validator_parity_complete_finding_passes_shared_validator`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::validator_parity_missing_verify_command_returns_none`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::validator_parity_missing_oracle_expected_returns_none`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::validator_parity_dynamic_oracle_returns_none`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::validator_parity_wrong_category_returns_none`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::validator_parity_no_related_tests_returns_none`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::validator_parity_no_missing_discriminators_returns_none`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::validator_parity_cross_language_bridge_returns_none`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::canonical_gap_id_derives_from_finding_id`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::canonical_gap_id_normalizes_backslashes`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::projected_receipt_command_is_canonical_receipt_write`
- `crates/ripr/src/output/typescript_packet_projection/tests.rs::must_not_change_includes_preview_clause_via_shared_function`
- `crates/ripr/tests/typescript_throw_class_repair.rs` — the added error class, followed to a closed gap

The eight fixtures serve as behavioral integration tests:

```text
fixtures/ts_repair_packet_complete   — complete contract (flips)
fixtures/ts_dynamic_oracle           — F1/F2: strong oracle + dynamic arg
fixtures/ts_heuristic_relation       — F3: heuristic relation only
fixtures/ts_cross_package_test       — F4: no related test
fixtures/ts_no_verify_command        — F5: no verify command
fixtures/ts_static_limit             — F10: dynamic dispatch static limit
fixtures/ts_cross_language_bridge_limit — F11: mocked module static limit
fixtures/ts_already_observed         — F12: strong exact oracle observed
```

The §8 consumer-routing migration is covered by existing LSP nets (zero
drift required) plus the new coupling-guard unit tests:

```text
crates/ripr/src/lsp/tests.rs::seam_code_actions_fail_closed_for_cross_language_target_unresolved
crates/ripr/src/lsp/tests.rs::gap_code_actions_suppress_repair_actions_for_cross_language_target_unresolved
crates/ripr/src/lsp/tests.rs::execute_command_collect_repair_packet_incomplete_gap_returns_sentinel
crates/ripr/src/lsp/tests.rs::execute_command_collect_repair_packet_complete_gap_returns_full_packet
xtask/src/main.rs::repair_packet_authority_guard_tests::*
```

## Implementation Mapping

The projection and its consumers share the packet validator.

```text
NEW  crates/ripr/src/output/typescript_packet_projection.rs
     (projection: typescript_gap_record_for, G-A–G-H checks,
      canonical_gap_id, receipt_command, route_kind mapping)

MOD  crates/ripr/src/output/preview_actionability.rs
     (uses computed repair_packet_ready
      via typescript_gap_record_for + validate_agent_gap_record_packet)

MOD  crates/ripr/src/output/mod.rs
     (registers typescript_packet_projection module)
```

The shared validator lives in (not modified):

```text
crates/ripr/src/output/agent_seam_packets.rs::validate_agent_gap_record_packet
```

The §8 amendment modifies consumer surfaces only (the authority in
`analysis/repair_route.rs` is not modified):

```text
MOD  crates/ripr/src/lsp/actions.rs
     (seam brief action gates on repair_packet_eligibility(...).eligible();
      gap cross-language suppression consumes the producer category constant)

MOD  crates/ripr/src/lsp/gap_artifacts.rs
     (single actionable-packet render-field contract:
      require_actionable_packet_render_fields, called by the ingest boundary)

MOD  crates/ripr/src/lsp/backend/command_handler.rs
     (command-time repair-packet renderer calls the shared render-field
      contract instead of re-walking packet fields)

MOD  crates/ripr/src/output/gate/repair_route.rs
     (comment only: 12-field completeness predicate is not the flip)

MOD  xtask/src/main.rs
     (check-architecture coupling guard + guard unit tests)
```

## Metrics

- `typescript_actionable_repair_packet_contract_status_proposed` — tracks
  the proposed status of this contract. The single behavioral metric is the
  binary `repair_packet_ready` value: exactly one fixture flips `true`
  (`ts_repair_packet_complete`), and all others stay `false`. Real
  route-quality metrics remain deferred to the TypeScript route-quality PR.
