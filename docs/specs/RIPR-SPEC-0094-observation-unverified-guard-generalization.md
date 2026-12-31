# RIPR-SPEC-0094: observation_unverified Guard Generalization

Status: proposed

Owner: product / swarm

Created: 2026-06-13

Linked issues:

- #1216
- #4404
- #4486
- #6297
- #7063
- #7794
- #7820
- #7966
- #12234
- #13037

Linked PRs:

- None yet

Support-tier impact:

- Narrows false-actionable over-claims for ReturnValue, FieldConstruction,
  SideEffect, and CallDeletion probes. Also closes a type-blind hole in the
  MatchArm guard from RIPR-SPEC-0093. Honesty improvement only; no tier change.
  Claim boundaries remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- No new crates, binaries, dependencies, parsers, or LSP servers.
- Register this spec in `policy/doc-artifacts.toml`.
- No schema version bump. The `discriminate.summary` message for the unverified
  case changes text only (not a new JSON field).

## Behavior

When a probe belongs to a family where the changed sub-expression must be
directly witnessed by an assertion to justify `exposed` (ReturnValue,
FieldConstruction, SideEffect, CallDeletion, MatchArm), and no assertion
confirms observation of that changed expression, the discriminate stage is
marked `weak` and the finding is downgraded to `weakly_exposed`. The
discriminate summary contains `observation_unverified`.

Observation confirmation differs by family group:

- **Value families** (ReturnValue, FieldConstruction, MatchArm): the only
  static confirmation signal is a `token_match` — an assertion whose text
  contains an identifier token of length > 3 from the probe expression (for
  MatchArm, restricted to the variant tokens after `::`). A value assertion
  whose oracle kind merely *shape*-matches the seam (e.g. an `assert_eq!`
  comparing whole objects) does **not** confirm; it must name the changed
  sub-expression.
- **Effect families** (SideEffect, CallDeletion): the canonical observer of a
  side effect or outbound call is a mock/expectation, a snapshot, or a
  whole-object equality capturing the resulting persisted state. These
  kind-match the seam without sharing a probe token. A genuine effect observer
  (`effect_observer_confirms`: `MockExpectation | Snapshot |
  WholeObjectEquality`) therefore confirms observation in addition to
  `token_match`. A plain non-observing assertion (e.g. `assert!(result)`) that
  only fired via the single-assertion escape hatch is **not** an effect
  observer, so it stays `observation_unverified`.

## Problem

RIPR-SPEC-0093 introduced `arm_observation_unverified` for MatchArm only.
The same structural gap exists for four other families: ReturnValue,
FieldConstruction, SideEffect, and CallDeletion. Each can reach
`exposed`/1.00 via the `assertion_count == 1` escape hatch without any
assertion token referencing the changed sub-expression.

Additionally, inside the MatchArm guard, token_match was computed type-blind:
for `Mode::Frozen`, the tokens include `["Frozen", "Mode"]`. A sibling assertion
for `Mode::Warm` contains `"Mode"` (shared qualifier), which spuriously cleared
`observation_unverified` even though the test only exercises `Warm`.

## Fix

### Part A: Generalize the guard

Replace the `is_match_arm` single-family predicate with `needs_token_confirmation`
covering `{MatchArm, ReturnValue, FieldConstruction, SideEffect, CallDeletion}`.
Rename `arm_observation_unverified` to `observation_unverified`. Apply the
start-pessimistic / token_match-clears logic to all covered families. The
discriminate message when unverified becomes:
`"Discriminator unconfirmed: no assertion text references this probe's changed expression (observation_unverified)"`.

### Part B: Variant-scoped MatchArm token_match

Add `match_arm_variant_tokens(expression)` to extract only the variant tokens
(identifiers immediately after `::`) from the probe expression. For MatchArm,
`has_token_match` uses only these variant tokens, not the full token set. This
prevents the shared enum qualifier from confirming a sibling-arm assertion.

### Part C: Effect-family observers confirm without a token

For the **effect** families (SideEffect, CallDeletion), the changed behavior is
a side effect or outbound call whose legitimate observer is a mock/expectation
or a persisted-state snapshot/whole-object assertion that kind-matches the seam
without naming a probe token. Generalizing Part A on `token_match` alone would
wrongly flag a real mock observer as `observation_unverified`. Part C adds
`effect_observer_confirms(assertion)` (`MockExpectation | Snapshot |
WholeObjectEquality`) and ORs it into the clear-signal **for effect families
only**. This is intentionally narrower than `oracle_matches_family` for effect
families — it excludes the broad `text.contains("assert" | "expect")` substring
matches, so a plain non-observing assertion does not clear the guard. Value
families are unchanged: only a `token_match` clears them.

## Non-Goals

- Running mutations or dynamic analysis.
- Changing token confirmation for Predicate or ErrorPath probes. The
  name-only relation rule below is family-independent and does apply to them.
- Bumping the JSON schema version.
- Changing the oracle-strength → discriminate-state mapping. A Medium effect
  observer (bare `MockExpectation`) remains `weakly_exposed` via the existing
  strength path; `exposed` still requires a Strong (exact-value /
  whole-object) discriminator. Part C only fixes *which* observers clear
  `observation_unverified`; it does not promote Medium oracles to Strong.

## Required Evidence

Per-family fixture pairs (blind and confirmed) plus the MatchArm qualifier-blind lock.

## Inputs

- A diff changing a return expression, struct field initializer, side-effect call, or call-deletion.
- Related tests found by `find_related_tests`.

## Outputs

- `weakly_exposed` with `observation_unverified` when no confirming assertion
  exists (value family: no `token_match`; effect family: no `token_match` and
  no effect observer).
- `exposed` when the discriminator is confirmed AND strong: a `token_match`
  with a Strong oracle (value families), or a Strong effect observer
  (exact-value / whole-object persisted state) for effect families.
- `discriminate.summary` contains `"observation_unverified"` only when the
  guard fires; otherwise the summary reflects oracle strength.

## Acceptance Examples

1. ReturnValue blind, must downgrade. Probe family `return_value`,
   expression `base * 2`, test `assert!(compute_score(3) > 0);`. Before the
   fix: `exposed` / confidence 1.0. After: `weakly_exposed` / confidence 0.92 /
   `observation_unverified`.
2. ReturnValue confirmed, must stay exposed. Probe family `return_value`,
   expression `x * SCALE_FACTOR`, test
   `assert_eq!(compute_score(3), 3 * SCALE_FACTOR);`. After the fix:
   `exposed` / confidence 1.0 (the `SCALE_FACTOR` `token_match` fires).
3. MatchArm sibling-qualifier blind (Part B), must downgrade. Probe family
   `match_arm`, expression `Mode::Frozen => -1,`, test
   `assert_eq!(classify(Mode::Warm), 1);`. Before the fix: `exposed` /
   confidence 1.0. After: `weakly_exposed` / confidence 0.92 /
   `observation_unverified`.
4. SideEffect / CallDeletion blind, must downgrade. Probe family
   `call_deletion` (effect), expression `notifier.send(order_id)`, test
   `assert!(result);` (a plain assert, no mock, no token). After the fix:
   `weakly_exposed` / `observation_unverified`.
5. SideEffect confirmed (Part C), must stay exposed. Probe family
   `side_effect`, expression `notifier.send(order_id)`, test
   `assert_eq!(*notifier.sent.borrow(), vec!["order-42".to_string()]);`. After
   the fix: `exposed` (a strong persisted-state observer; `token_match` on
   `notifier`; the effect observer kind-matches the seam).

In `observation_verified_side_effect`, this call is the function's tail-return
expression, so its aligned diff produces SideEffect and ReturnValue probes,
not CallDeletion. The payload assertion observes the effect; it does not assert
the returned boolean. Genuine standalone-call deletion has its separate
semicolon-terminated control in `observation_verified_call_deletion` (#8954).
The aligned `observation_verified_semicolon_effect` twin pins the standalone
call at line 18 and `true` at line 19: exactly CallDeletion + SideEffect, both
`exposed`, with one finding per family in the honesty corpus. Runtime payload
and deletion controls are effect evidence; both payloads returning `true`
supply no returned-value discriminator.

A bare Medium mock observer (`mock.verify();`, no token) clears
`observation_unverified` via Part C but remains `weakly_exposed` because Medium
strength maps to a weak discriminator; see Non-Goals.

## Strongest-oracle confirmation (#4404)

For the families requiring observation confirmation, oracle strength and its
confirmation must come from the same matched assertion. A weaker assertion
that names the changed expression cannot confirm an unrelated strongest
oracle, even when both assertions occur in one test. The same rule applies
across related tests and is independent of encounter order.

An equally strong confirmed assertion can supply discrimination in either
order. Related candidate assertions remain visible. When weaker confirmation
exists but the strongest oracle lacks its own confirmation, discrimination
stays weak and names `oracle_confirmation_mixed`; the existing
`observation_unverified` narration remains for cases with no confirmation.

This is a bounded correction to evidence aggregation. Existing confirmation
matchers remain heuristic: it does not establish general source-to-sink
identity or resolve literal-token coincidence independently.

Proof: `strongest_oracle_cannot_borrow_weaker_assertion_confirmation`,
`equally_strong_confirmed_oracle_preserves_discrimination_in_either_order`,
and the `oracle_confirmation_mixed` fixture registered in the honesty corpus.

## Direct collection StateWrite observer (#4575)

One effect family is admitted through the existing `PropagationWitnessV1`
direct-sink authority: a bare-identifier collection mutation such as
`items.push(5)` whose receiver is a passed mutable collection.

Confirmation for that family requires the assertion's **primary observed
subject** to be that same receiver, and to end there:

- `assert_eq!(items, expected)` observes the collection passed to the owner.
  If the test rebinds or reassigns `items` between the call and the assertion,
  the assertion reads the replacement and the push stays unverified (#18410).
  The same holds when the test keeps the name but may discard or overwrite the
  owner's write first: a later `&mut items` lent to a std, type-associated or
  method-call callee (`mem::take`, `mem::swap`, `Vec::clear`, `w.append`), a
  borrow of part of it, a method other than a read, `reserve` or a sort
  (`clear`, `truncate`, `retain`, `fill`, `pop`, `iter_mut`, a push), an index
  write, or an unknown macro naming `items` (#18524). This is fail closed: a
  harmless push or `dedup` also withholds credit. A later whole `&mut items`
  loan keeps credit only when the callee is shown to call the owner: an
  import of the owner under another name, a free function every same-named
  definition of which calls the owner, an associated function
  (`Bag::f(&mut items)`) every impl definition of which calls it, or a
  tuple-struct constructor (`Bag(&mut items)`) every impl method of which
  calls it. Any other callee, including a local helper that
  overwrites the vector or a name the index cannot resolve, withholds credit
  (#18565). Forwarding is matched by call name, so a helper that calls the
  owner and then also clears the vector still keeps credit.
- `assert_eq!(items.len(), 1)` and `assert_eq!(items[0], 5)` observe a read of
  `items`.
- `assert_eq!(items[..], expected)` observes a whole-slice read of `items`.
- `assert_eq!(items.capacity() >= 1, true)`,
  `assert_eq!(items.is_empty() || true, true)`, and
  `assert_eq!(items.len() * 0, 0)` do **not** observe `items`: a trailing
  operator after the first read is not a discriminator, and `capacity` is not
  a value-read. They stay `observation_unverified` / `weakly_exposed` (#7135).
- `assert_eq!(other, expected)` and `assert_eq!(other, items)` observe
  `other` and stay `observation_unverified`.
- `assert_eq!(items.clear(), ())` and `assert_eq!(items.push(1), ())` observe
  the mutating call's return, not the collection, and stay unverified.
- A quoted `assert_eq!(items, …)` inside another assertion does not confirm
  the collection sink.
- A return-value assertion, a string containing the callee name, or an
  unrelated mock does not confirm the collection sink.

`self.field.push`, `cache.insert`, `items.insert`, helper/dynamic receivers,
and other effect families keep the existing Part C path. This does not absorb
oracle-pooling (#4404) or rewrite the shared witness type (#3160). The first
admitted method is `push` only; `insert` is a later sibling because it collides
with delivered CallDeletion goldens.

### Exact mutable field arguments (#7966)

The same observer binds a bare push receiver parameter to an exact field
projection passed by `&mut` in a direct owner call, for example
`add(&mut b.0, 11)` followed by `assert_eq!(b.0, vec![11])`. Named fields
(`b.items`) use the same rule. This credit requires:

- the owner body contains only the unconditional parameter `push`;
- the asserted single tuple/named field and receiver referent are the same
  standard prelude `Vec` or `std::vec::Vec` of unshadowed integer types admitted by the shared
  value-equality authority. Raw type bindings retain the same name identity.
  The same-file root is a uniquely bound direct struct construction, without
  competing constructor calls/values, generic declarations or field attributes.
  Its declaration shares the owner's lexical module, enclosing the test's
  module; a same-named sibling declaration does not establish this binding.
  Constructor imports through another module refuse even when that module's
  source is absent from the index; only direct local namespace imports qualify.
  Constructor definitions in macro token trees and arbitrary macro expansion
  also refuse this bounded binding; the observation's assertion/vector macros
  retain their separate canonical admission.
  Attribute and derive expansion is likewise unestablished: captured source
  must use only ordinary `#[test]` and `#[cfg(test)]` harness attributes,
  without imports binding those names. The carried source-routing authority
  must establish this same-file declaration as its own Cargo target root;
  out-of-line parent bindings remain unestablished.
  Standard-library root bindings and closed `std`/`core` manifest authority must also
  admit standard identity; qualified spelling alone is insufficient;
- the shared free-call binding authority admits that exact called owner;
- the test constructs the root value, then calls the owner and compares the
  same projection in an admitted top-level `assert_eq!`;
- the expected vector contains independent unsuffixed decimal integer literals and `vec!` has
  no competing macro binding;
- no other statement between construction and assertion uses that root, and
  no other owner-call argument uses it. Raw identifiers (`r#b` and `b`) name
  the same root for this refusal;
- assertion and vector macro admission retains the run's syntax authority,
  including binding evidence from withheld files in a narrowed diff index.

A different field or receiver, an unrelated or self-computed assertion,
aliases, rebinding, intervening mutation, indexed/dynamic projections,
custom equality, receiver coercion from a custom field, constructor shadowing,
conditional/attributed pushes and deferred owners grant no new credit. This
bounded rule does not extend guarded-input inference (#7964) or iterator
closure projection (#7858). Plain-local observation keeps its existing rule.

Proof: the public check and compiling behavioral controls in
`owner_pin_execution::field_projected_collection`, the collection argument
fixtures, and their independent evidence-promotion-honesty assertions. The
wrong-value and deleted-push controls are runtime evidence, separate from
static verdicts.

Proof: `mutating_collection_a_while_asserting_b_stays_unverified`,
`asserting_affected_collection_retains_confirmation_in_either_order`,
`direct_collection_push_completes_effect_target_and_rejects_wrong_observer`,
`collection_subject_must_end_after_root_index_or_value_read`,
`direct_collection_trailing_operator_and_capacity_stay_weakly_exposed`,
`direct_collection_state_write_requires_complete_witness`,
`cache_insert_call_deletion_keeps_legacy_syntax_propagation`, and
`direct_collection_mutation_discriminates_actual_observer_not_sibling_collection`.

## Sibling effect oracle provenance (#7794)

When an actual related test reaches the owner, a SideEffect or CallDeletion
oracle related only by file/module proximity cannot confirm observation from
its kind alone. Its matched rows remain visible with
`observation_unconfirmed` when no other confirmation applies. A whole-object
equality on a sibling parser result cannot observe an aggregation effect just
because it has the right oracle kind.

This rule narrows only the existing kind-based effect confirmation branch;
collection/field and token confirmation retain their authority. Proximity
without an actual owner caller and opaque macro invocation retain their prior
reading. A workspace `macro_rules!` body that names the owner, or a
name on the way to it, opens only the tests with that macro on their own path
(#21005): a test that names the macro, calls a function that uses it, or calls
a function its body declares around the mention. Past the macro, a function
passes the path on where it is only named (`map(one)`), and so does a
`use .. as` name of it or a `const` or `static` whose initializer names it or
the macro. A body that declares a language-dispatched method there, or a `fn`,
`use .. as` name or constant whose name the invocation supplies, still opens
every test. So does a trait-impl method past the macro, which code outside the
workspace may run under another name (`parse` runs `from_str`), and a chain past
the transitive depth. A function that names the owner without a macro on its way
is followed only where it is called, as it is in a crate without the macro.
Direct and helper effect observers retain credit. Indexed implicit
trait dispatch retains the established effect-observer reading (#7820): owners
reachable from known trait methods such as `Iterator::next` and `Add::add`
are distinct from unknown standard calls and lexical containers. Free and
inherent methods with those names do not gain this allowance, even beside
a same-name trait declaration. Direct dispatch is bound to the actual owner;
a reverse name path requires a unique indexed trait declaration. The current
observer test must also contain a dispatch witness on a receiver bound to that
impl: a loop, recognized operator, `for_each` or explicit method call. Merely
indexing or constructing the implementor cannot authorize a parser equality.
A refused parser row retains `observation_unconfirmed` even beside another
confirmed observer. Both effect families have paired direct/reverse positives
and unused/wrong-receiver/free/inherent/ambiguous negatives. Unknown standard
method dispatch does not itself establish that an equality observes the changed
effect; this slice neither rules out that dispatch nor resolves value flow.
This is separate from #7778's predicate/string-literal guard and preserves
#3161's broader propagation limits.

For an implicit shared-sink assertion, an empty destructor on a different bare
type in a separate leaf file may coexist with credit (#9407). A destructor in
the owner, dispatch or test file, a possible parent module, a nonempty or
unresolved destructor, or an unknown expansion still withholds that credit.

Proof: `sibling_effect_oracle` public API metamorphic and direct-effect controls,
loop/operator preservation and free/inherent-name refusal controls,
the exact consumer fixture `rust_sibling_effect_oracle`, the compiling review
counterexample `rust_unused_trait_effect_oracle`, and their independent
honesty-corpus invariant. Native removal experiments are separate runtime
evidence rather than a static mutation claim.

#### An equality that never sees the write (#20707, #20713)

A brace anywhere in an equality, also inside a string, gives it the
whole-object kind, and that kind alone confirms an effect. So
`assert_eq!(s.name(), "{buf}")`, a `Display` rendering that prints another
field, and `assert_eq!("Other(3)", format!("{:?}", o))` of an unrelated object
read as noticing `self.log.push(value)`. The kind stays; the credit is
withheld when both compared values are read whole and the changed write
reaches neither.

A value is read whole when every step to it is followed back to literals:

- the statements of the test before the assertion, in order: a binding, an
  assignment, `clear()`, `truncate(0)`, a call that runs the owner on the
  object, and a call that is lent the value (`run(&mut bag, &mut out)`), whose
  body has to be straight-line code that gives that argument nothing but
  literals and does not name it in the changed statement;
- a function, method or constant of the workspace whose body is one
  expression, a struct literal, a declared field, and std methods of numbers,
  strings and vectors;
- a `format!` whose shown values are plain, a derived `Debug`, or a
  `Display` that is one such `write!` and is not the owner.

For `self.<field>.<mutator>(args)` the written state is that one field, under
the gates of Part D: the declared std type of the field, no user `Drop`, no
argument that uses receiver state or may write elsewhere
(`push(std::mem::take(pending))`), and an owner that reads the field nowhere
else. Another field of the object, and a method that returns a constant or
another field, are then known not to show the write.

Everything else keeps the Part C reading, because an unread step may carry the
write: a method behind `Deref`, an index, an iterator the owner advanced, a
loop, a `format!` in a method or `Display` that shows the written field, a
buffer lent to the owner, a value of a type the reader cannot name. The rule
only withholds credit, and does nothing where the kind is not whole-object.

Proof: `a_brace_in_a_string_is_not_a_whole_object_comparison`,
`the_whole_receiver_still_observes_the_write`,
`a_rendering_of_the_written_text_observes_the_write`,
`a_rendered_buffer_is_credited_however_it_is_built_or_shown` and
`a_written_field_read_through_another_reader_keeps_its_credit` in
`crates/ripr/tests/unobserved_change.rs`.

## Part D: a whole-object effect observer must be able to carry the effect

Part C lets any whole-object equality confirm an effect-family probe. That is
sound only when the compared object can hold the state the effect writes. The
verdict-corpus case `ledger-receive-refresh-low-stock` inserts
`self.refresh_low_stock(sku);` into `Inventory::receive`; the helper writes
only `self.low_stock`, read only by `is_low`, and no test reads `is_low` after
a `receive`. `assert_eq!(inv.history(), &[..])` and
`assert_eq!(receipt, Receipt { .. })` confirmed the call, so the finding read
`exposed` although the mutant's tests passed.

The owner side is established once per probe (`EffectStateCarrier`) and only
when the written state is statically bounded:

- the probe is a `CallDeletion` or `SideEffect` probe;
- the changed expression is exactly `self.callee(args)`, with no `?` and no
  `&mut` argument, in a method of an inherent or trait impl in a
  parser-backed file;
- `callee` resolves to exactly one `&mut self` method (a by-value `mut self`
  does not count) of the same self type with no return type and no `&mut`
  parameter, and no trait, unparsed or other-type method shares its name;
- the callee and every `self.method(..)` it calls transitively touch state
  only through `self.<field>`: no bare `self`, no free function call, no
  path-qualified call (`Audit::record(..)`, `crate::audit::record(..)`, and
  also `Self::record()`, which is not traversed) outside std roots (`std`,
  `core`, `alloc` and the primitive types), no field method outside the
  read-only list and known collection mutators (`self.file.write_all(..)`
  and `self.sink.publish(..)` are out), no chained method outside those
  lists and the entry/`Option` chain helpers (`or_insert`, `unwrap`, ...;
  `self.journal.as_ref().write_all(..)` and `self.tx.clone().send(..)` are
  out), no turbofish method call outside those lists
  (`self.events.record::<Low>(..)`), no std path into `fs`, `io`, `env`, `net`, `process`,
  `sync` or `thread`, no method call on a parameter or local outside the
  read-only and pure by-value list (`sink.record(..)` is out, `sku.trim()`
  is in), no `borrow`/`get_mut` handle access, no non-pure macro, no `ref mut` pattern, no interior
  mutability marker or `unsafe`, and every transitive self call resolves the
  same way;
- the callee writes at least one field, and the self type's single braced
  `struct` declares every written field with std collections, `Option` and
  primitives only (a user type's `push` or `AddAssign`, or a user key's
  `Ord`, runs user code);
- the workspace index is complete, since an omitted file may hold a
  same-name method, a `Drop` impl or the type's definition;
- the workspace has no user `Drop` impl, since a collection mutator that
  removes or replaces a value would run it;
- the owner itself, apart from the changed call, reads no written field,
  uses no bare `self` and calls no other reading self method. An owner that
  reads the state back (`if self.low_stock.contains(sku) { self.log.push(..) }`)
  can move it into any field a whole-object equality compares.

A field counts as written for an assignment, a compound assignment, a
`&mut self.field` borrow, an index, or a method call on it outside a fixed
read-only list (`get`, `contains`, `len`, `iter`, ...). A self-type method
reads a written field when it uses the field other than as a discarded
statement-level store (`insert`, `push`, `remove`, `clear`, ...), passes the
whole receiver (including an inline `format!("{self:?}")` capture), or calls
a reading or unresolved self method.

With a carrier established, a whole-object equality confirms the effect
only when one of its identifiers may hold a written field: the field itself,
a reading method, the self type's name, a method name defined on another
type or in a trait, or a binding that is not provably non-carrying. A
binding is provably non-carrying only when its single `let` initializer in
the test is itself non-carrying, for example a value returned by a resolved,
non-reading method of the self type (`let receipt = inv.ship(..).unwrap();`).
A binding with no `let`, several `let`s, or an unresolved method call on it
(`inv.clone()`) is followed to its initializer or treated as a carrier. A
`let` annotated with the self type, any `let mut` binding, a macro
initializer (`format!("{inv:?}")` may capture the receiver), and any shared
handle (`Rc`, `Arc`, `Weak`) carry.
A field read on a binding (`receipt.sku`) is decided at the field when the
field belongs to the self type; any other field (`app.inventory`) may hold
the receiver, so its binding is resolved as above. A call through a std or
primitive path (`u32::from(..)`, `String::from(..)`, `Vec::<Event>::new()`)
is decided by its arguments; any other free or module-path call
(`setup()`, `fixtures::stocked()`, or an associated function of a non-std
type such as `TestBed::with_inventory()`) may return the receiver and carries.

A whole-record equality of an immutable `let actual = finish(..);`
can rule out a carrier when the same-file helper's entire body constructs a
record of literal fields and the other compared operand constructs the same
record from literals. The record must resolve to a declaration with derived
value equality. The helper takes no arguments or one bare receiver-type value.
Intervening standalone standard assertions cannot rebind the immutable receipt.
Each receives its own observation decision. A confirmed sibling supplies its
own credit, while the fixed receipt's row records `observation_unconfirmed`.
A state-dependent result or expected operand, an intervening write, custom
equality, or unresolved call leaves the existing carrier reading in effect
(#18454).

State can also reach a non-reading observer through a later test action. When
the test calls a `&mut self` method of the self type, other than the owner,
that reads a written field (`inv.reorder()` turning `low_stock` into log
entries, or `Inventory::reorder(&mut inv)`), or a `&self` reader that also
reaches outside the object (one writing the field to a file), every
whole-object equality in that test is admitted, because the observed field
may now depend on the written one. Call order is not established, since the owner may be reached
indirectly. A `&mut self` method that reads no written field (`inv.ship(..)`
in the corpus case) does not admit: it cannot move the written state.

A helper hand-off is judged at the read (#18405). In a straight-line test a
call on an owner-typed local can feed a later helper. For a mutable loan,
the simple same-file helper must transfer the written state through that
parameter: it calls a mutating reader, or a read of the changed state guards a
write. A shared or unresolved hand-off supplies no such link. A local
initialized from such a read captures the state at its initializer. A helper
result can carry the written state. Reassigning the receiver from a by-value
helper requires the same state transfer and a direct return of that parameter.
A fresh receiver or an identity function cannot link a later non-reading
receipt to the changed state. A mutable alias must be passed on to a
call. A resolved non-reading method of the self type cannot transfer the
written field. Passing an unrelated argument, or handing off the receiver
after an independent receipt was computed, supplies no evidence for that
receipt. A generic helper hand-off alone does not establish an external file
write. The separate rule for a resolved reader method that publishes state
still applies.

For a cloned receiver (#18000), the same by-value helper may receive
`inv.clone()` when the indexed workspace establishes the standard derived
Clone and Default of a non-generic record with built-in scalar fields. The
initial owner call on that default receiver supplies a literal amount. The
refresh must set its initially false flag by comparing that actual scalar
with a literal threshold, enabling the helper only in the changed program. The
helper must return its parameter after the changed state guards a call that
adjusts a scalar by a nonzero amount. The immediately following receipt must
return that very scalar, directly or after a zero offset, in the single
field of a record with derived equality. The next comparison must assert the
captured receipt against the resulting literal value of that field. A custom clone, an
unrelated receipt field and a receipt computed before the helper do not
establish this path.

When any owner-side gate fails, the Part C reading stands: any whole-object
equality confirms. Refusing the confirmation would turn `exposed` into an
actionable gap, and a wrong actionable signal is worse than a missed
advisory, so an unbounded effect keeps the credit. Mock expectations and
snapshots are never refused, and a `token_match` still confirms on its own.

Residuals: methods generated by derive or attribute macros are invisible to
the reader scan (an unresolved method on a binding falls back to that
binding's initializer), and state shared through `Rc`/`Arc` without an
interior-mutability marker in the scanned bodies is not detected.

Proof: `crates/ripr/src/analysis/classify/effect_carrier/tests.rs`
(`ledger_carrier_bounds_written_fields_and_readers`,
`whole_object_equality_confirms_only_when_it_can_hold_the_written_field`,
`unbounded_effects_keep_the_part_c_reading`,
`a_mutating_reader_called_by_the_test_carries_the_written_state`,
`path_calls_and_ref_mut_patterns_keep_the_part_c_reading`,
`primitive_and_std_path_calls_do_not_count_as_fixture_helpers`) and the verdict-corpus row
`ledger-receive-refresh-low-stock`, which moves from `false_exposed` to
`ideal` (`weakly_exposed`, `observation_unverified`).

### A free function that takes the receiver (#6753)

The carrier also bounds a call that hands the receiver to a free function:
`callee(self, ..)`, `callee(&mut *self, ..)` and `module::callee(self, ..)`.
The callee is resolved by identity, not bare name: exactly one free function
of that name takes `&mut` of the self type with no return type; for a
path-qualified call no other function of any kind (a second module's
function, an associated function) shares the name, the path's last module
segment is the callee file's module or an inline `mod` of that file, and the
root is not a type or std path; a local binding, closure parameter or nested
`fn` of the same name in the owner shadows it. The written fields are those
the callee writes through its parameter.

When the probe lends the receiver (a bare `self` argument, `&mut self`,
`&mut *self` or `&mut self.field`) and the strict carrier is not established,
the call's writes are not bounded. Part C no longer lets such a call be
confirmed by a whole-object equality that compares only projections of a
binding (`s.history()`, `s.log`): a projection cannot be shown to read what
an unbounded call wrote. Two readings remain. When the callee resolves and
its writes are known, the gates that only mean "the state is not confined to
the object" (user-typed field, the owner reading a written field, a user
`Drop`) are skipped and the projection confirms only when it reads a written
field. A call whose every receiver lend is `&mut self.field`
(`std::mem::replace(&mut self.log, ..)`, `set_low(&mut self.low, ..)`) can
write only those fields, so they are its written fields whatever the callee
is. A `self::callee(self)` path is a path, not a method call. When the callee
cannot be resolved or its writes cannot be bounded, an equality whose operands are all projections of bindings (through `let`
aliases, `h` in `let h = s.history();`) does not confirm; a whole receiver
(`assert_eq!(s, expected)` with `s` built by the self type), a free-call
result, an unknown binding or an inline format capture keeps the Part C
reading. An alias is the `let` in scope at the assertion, so a shadowed name
reads its last value, and a name in a tuple `let` reads its own element when
both sides are plain tuples of one length. One free call counts as a
projection (#19159): the workspace's only function of that name, whose body is
just a member chain on the receiver it borrows
(`fn history_of(s: &Store) -> Vec<Event> { s.history().to_vec() }`), whose
return type does not name the self type, and which reads no field the callee
is known to write. The result is `weakly_exposed`, not `exposed`; a missed projection
credit is the intended direction (`rust_effect_receiver_*` fixtures and
honesty-corpus cases).

Proof: `effect_carrier/tests.rs` (`receiver_free_fn::*`) and the
`rust_effect_receiver_*` fixtures.

## Name-only relations cannot supply the oracle (#4486)

A related test whose only tie to the owner is its name has no evidence of
running the changed code. The ties that count as name-only are
`weak_token_substring` (the name shares a changed token) and
`owner_named_test` (the name contains the owner's name, with no captured
call, helper chain or assertion affinity). When another related test reaches
the owner, a name-only test's assertions stay listed but cannot supply the
credited oracle strength, its confirmation, or clear `observation_unverified`.
Reach-bearing relations are the direct and helper owner calls, assertion
target affinity, and seam callee calls.

Same-file and same-module relations are neither reach-bearing nor name-only:
`reach.rs` already treats them as proximity without reach, so they do not
switch this rule on, and they keep crediting their own assertions because
they commonly exercise a private helper through the module's own entry point.
When no related test is reach-bearing, reach itself is `no` or `weak`, so the
finding cannot read `exposed`, and name-only assertions keep their previous
reading.

The rule is family-independent because it concerns which test supplies the
oracle, not how an assertion confirms the changed expression.

Proof: `name_only_test_cannot_supply_the_oracle_for_reach_from_another_test`
and the `proximity_name_oracle_not_credited` fixture, registered in the
honesty corpus.

## Same-file tests cannot confirm a match arm beside a reaching test (#6297)

A match arm's variant token (`Unit::Fortnight`) names an enum value that every
function handling the enum shares, so naming it does not tie an assertion to
the changed owner. When a related test is reach-bearing (as defined above,
except a seam callee call, which runs the seam's callee rather than the owner),
a test related only by `same_test_file` or `same_module` still credits its
oracle strength but cannot confirm a match arm's observation unless it may run
the owner. It may when its body invokes a macro other than the assertion and
formatting macros, or when it calls the owner, a production function with a
name path to the owner within the transitive-reach bound (RIPR-SPEC-0114), or
a lower-case name with no indexed function (a std or trait method can dispatch
into the owner). It also may when the owner is, or its name path runs through,
a trait method Rust calls without naming it (`fmt` behind `format!`, `eq` behind `==`,
`add`, `index`, `deref`, `next`, `drop` and the like), since such a call leaves
no call fact. Only a trait impl or trait method of that name counts; a free or
inherent `fn fmt` or `fn clone` is reached by name only, and an unknown
container (lexical fallback) counts. Only a test whose calls are all constructors or indexed
functions with no name path to the owner is withheld. When no related test is
reach-bearing, same-file and same-module tests confirm as before.

Without this rule a same-file
`assert!(matches!(Unit::from_str("fortnight"), Ok(Unit::Fortnight)))` made the
`Unit::Fortnight =>` arm of an unrelated `seconds` function `exposed`, and
rewriting only that assertion moved the arm to `weakly_exposed`.

The rule covers match arms and, since #7063, an exact error variant. An
`error_path` or `return_value` probe whose changed expression constructs
`Err(E::Variant)` (including the turbofish form `Err::<T, E>(E::Variant)`)
or returns it through `.ok_or(E::Variant)?` (the RIPR-SPEC-0106 identity
owner, `changed_error_variant`) names a variant every function returning `E` shares, so a same-file
`assert!(matches!(refund(20_000), Err(PayError::Limit)))` cannot confirm
`deposit_cap`'s `return Err(PayError::Limit)` beside a test that calls
`deposit_cap`. Its summary names the error variant instead of the arm. Any
other return-value token names the changed expression itself, and the #4486
same-file credit stays for other families.

When the arm stays unconfirmed and such a test was withheld, the discriminator
summary says that a test which only shares the file or module cannot confirm
the arm, instead of claiming no assertion names it.

Proof: `match_arm_proximity_test_cannot_confirm_beside_reaching_test`, the
`match_arm_proximity_confirmation_not_credited` fixture, and its control
`match_arm_proximity_wrapper_confirms` (a same-file test of a public wrapper
keeps `exposed`), both registered in the honesty corpus. The production-path
two-state pin `editing_from_str_fortnight_does_not_flip_the_seconds_arm`
runs both of the issue's `from_str_fortnight` assertion shapes through
`check_workspace` and requires the same `weakly_exposed` class.

A test related only by file or module is also withheld when one of its
assertions calls an indexed function with no call or `macro_rules!` path to the
owner and calls nothing that has one, even if the test makes an unindexed call
(`.unwrap()`) that could reach the owner by name (#11552). Such an assertion
reads that function's result: `TokenBucket::reduce`'s `OverConsumption` does not
confirm `RateLimiter::consume`'s arm. The refusal is per assertion, needs no
other reaching test, and only withholds. An assertion over a local also
reads the local's initializer (`let reduced = reduce(tokens, 10);
assert_eq!(reduced, Reduction::Over(..))`), resolved by the same single
immutable `let` reader the self-computed expected value uses (#12056). A `mut`
local, a local bound more than once, and one the scan cannot read add nothing,
so such an assertion stays unattributed and keeps its credit; a macro that
takes the owner as an argument (`run!(consume)`) is also invisible to the
closure.

Proof: `match_arm_proximity_test_pinning_another_function_cannot_confirm`, the
`match_arm_proximity_other_function_not_credited` and
`match_arm_proximity_bound_other_function_not_credited` fixtures; the wrapper control
above shows a call that reaches the owner is not withheld.

The assertion refusal distinguishes a bare call from a receiver call even
when their leaf names are equal (#12234). `widget.consume()` does not by
itself pin free `consume`, and bare `consume()` does not pin an inherent
method of that name. The actual owner definition supplies the container
kind. A unique indexed opposite-kind definition is only a candidate: the
existing free-call binding or inherent receiver authority must establish
the actual target in the selected source assertion. Every matching call
in that assertion must agree. Another call elsewhere in the test cannot
supply this authority; local callable bindings and unindexed receivers
remain uncertain.

The candidate's actual function and enclosing impl scopes, including the
associated-item list, must preserve the read source. An unread rewriting
attribute retains uncertainty even when the source body has no calls.
Call absence alone is insufficient: a constant, field or local can carry an
owner-produced value. The refusal therefore requires a closed value grammar.
The selected assertion's evaluated operands must be direct candidate calls
with literal inputs, literals, or established enum values; arithmetic around
calls, conditions, nonliteral inputs and other value reads retain uncertainty.
Custom assertion messages retain uncertainty because they can carry an
owner-produced value into an expected panic; this rule has no message resolver.
The candidate body may read only established primitive parameters, literals,
built-in primitive expressions and literal/wildcard match arms. Locals, fields,
globals, indirect values and outgoing callables remain uncertain.

Only actual parsed `Enum::Variant` constructors are treated as non-calling:
the enum and function must be established in the same file-root scope, no
indexed callable may compete for the variant name, and the existing declaration
and rebinding authority must accept the path. The complete asserted value also
requires primitive comparison or the existing enum value-equality and closed
Drop authority. Manual equality that reads a constant cannot be dismissed
because the candidate's source body is independent. The existing closed-scope
authority establishes standard derive bindings; generic function or impl
contexts remain uncertain. Its binding scan is memoized by exact source bytes
and requested names within the analysis index. The general entry-type
declaration guard is unchanged.

Unrelated wrapper chains intentionally retain uncertainty. Returned-function
invocation, opaque or unsupported assertion syntax, ambiguous dispatch and
implicit owner paths also retain uncertainty. Generic, raw and Unicode function
values inside genuine wrappers retain their previous evidence without a new
function-value name resolver. Qualified and unread call paths retain their
previous behavior, including UFCS. This bounded refusal reuses existing binding
readers and does not broaden the seam kinds to which the per-assertion guard
applies.

The full and compact repo views and their published related-test oracle
read the same refusal. Proof: `assertion_call_kind_separates_same_named_free_and_receiver_owners`,
`opposite_kind_enum_constructor_admission_preserves_declared_context`,
`same_named_opposite_kind_wrappers_keep_owner_uncertainty`,
`opposite_kind_indirect_function_values_keep_owner_uncertainty`,
`opposite_kind_unrelated_wrappers_keep_call_uncertainty`,
`opposite_kind_unicode_function_values_keep_owner_uncertainty`,
`opposite_kind_returned_function_items_keep_owner_uncertainty`,
`opposite_kind_callback_values_keep_owner_uncertainty`,
`assertion_call_kind_keeps_unresolved_and_implicit_inputs_uncertain`,
`assertion_target_identity_is_local_to_each_oracle`,
`opposite_kind_value_dependencies_keep_owner_uncertainty`,
`same_named_call_kinds_refuse_only_wrong_owner_repo_oracles`,
`same_named_call_kinds_keep_diff_owner_observation_scoped`, and
`same_named_call_kinds_preserve_real_wrapper_and_binding_paths`. The independent
honesty case `rust_repo_exposure_same_named_call_kinds_not_promoted` pins
both wrong-owner published oracles to `none` beside genuine direct-call
controls. Classified caches use the next allocated generation; the report
wire schema is unchanged.

The repo-seam grip view applies the same refusal to a `predicate_boundary` seam
(#12434), gated differently. A related test whose only relation is proximity
(`same_test_file`, `same_module`, and the other relations that do not establish
reach) lends the seam no oracle strength when its assertion pins another
indexed function, but only once some related test establishes reach of the
owner (a direct or helper owner call, or a followed re-export). With no such
test the proximity test keeps its credit and the seam stays
`activation_unknown`, because the refusal would otherwise turn a missing reach
into a `reachable_unrevealed` verdict. The gate reads every related test, not
only the rank-limited set that is published. `match_arm` seams refuse
unconditionally (#12132).

Proof: `proximity_test_pinning_another_function_lends_a_predicate_boundary_no_oracle`
and the `rust_repo_exposure_proximity_other_function` honesty case, whose
`wait < 5` boundary pin is `none` beside the `same_test_file` relation.

The gate attributes an assertion the way `ripr check` does: a local the
assertion reads is the function that bound it, so the local's single immutable
initializer joins the assertion text before the "pins another function"
decision (#12056, #12264). `let r = reduce(3); assert_eq!(r, ..)` lends the
owner no oracle, while a local bound to the owner's own call keeps its credit.
Proof: `proximity_assertion_on_a_local_bound_to_another_function_lends_no_oracle`.

### Tests that cannot run the owner (#12256)

The repo-seam grip view drops an assertion that calls no indexed function when
its test is tied to the owner only by proximity or assertion affinity and ripr
can show the test cannot run the owner. This holds with or without another test
that reaches the owner. Locals the assertion reads count with their
initializers.

`ripr check` in diff mode reads the same view when it asks whether a repair can
start, so its output changes where a proximity test's call-free assertion was
the borrowed evidence (the reason no repair start is offered, for one), and
only there.

An assertion that calls an indexed function is not judged here. The
other-function refusals above decide it, so a seam whose related tests are all
proximity-only still keeps such an assertion's credit (#12434, #12600).

"Cannot run" is read over names, not call edges. Any item that writes a marked
name is marked, and every name that brings a marked item into use is marked in
turn, starting from the owner's name. Items include functions (test functions
too), statics, constants, types, traits, `macro_rules!` definitions and `use`
renames. A trait impl is brought into use by its type's name, because `Drop`,
`Add`, `Display` or `Deref` run with no method named. So a function passed by
value, a function pointer held in a struct or a `static`, a helper passed to
`map` and an implicit trait impl keep the test's credit. A raw identifier is
the same name as its plain spelling (`r#match` is `match`). Rust sources that
file discovery skips but a `mod` can still mount (`src/generated.rs`, a
`// @generated` file) are read the same way (#20863). No content hash covers
those files, so the seam cache key folds a digest of their names and text. An
edit to one of them is a cache miss. The portable identity folds the same
digest. A workspace without such files keeps its key and identity.

The key's walk stops past 500,000 directory entries or 256 MiB of skipped
text. A tree past either bound has one constant identity, and a path that
permission hides is named in the identity beside the digests of the rest. Both
are reused: the readings ask the key's identity first, and in either state they
read none of the skipped text and keep credit. The readings are also in doubt
past their own 16 MiB bound, where the key still follows every file's text. Any
other read failure makes the key never reused and withholds the portable
identity.

The key digests those files before the analysis reads them. A result is stored
only when the texts the analysis read are the ones the key digested, and not
when that read failed, so an edit or a one-off read error during a run is not
replayed by a later one.

Some uses do not write the item's own name, so the reading also follows these:

- A type alias or a `use .. as` rename: a marked alias marks the types it
  stands for, so `impl Write for Req` is reached through `Request`. An
  attribute naming the alias of a type that holds a marked item
  (`with = "Codec"`) is reached too.
- A module or type that holds a marked item, named in an attribute (strings
  and fields included, as in `#[serde(with = "crate::codec")]`), in a `use`,
  an item macro or a `#[path]` module declaration. Modules are read from
  inline `mod` blocks and from file paths, skipped sources' included. A string
  can name a skipped source by a path this reading does not follow, so a
  marked item there is also taken to be named by any string-valued
  attribute.
- An item registered or exported without being named (`global_allocator`,
  `panic_handler`, `alloc_error_handler`, `export_name`, `no_mangle`,
  `link_section`, `linkage`, `used`, `typetag`, beside `ctor`, `dtor` and
  `distributed_slice`): if it writes a marked name, every test keeps credit.

Anything the reading cannot close keeps the earlier credit: the test takes
parameters; it has a macro ripr cannot read or a parenthesized callee; it makes
a call ripr cannot place (a test helper called by name, an unindexed free
function, or an unindexed method while a trait method leads to the owner); the
name walk cannot follow the owner; a source file does not parse, or the
skipped sources cannot be read; the workspace
writes `include!` anywhere (as an item,
inside an expression or a macro's arguments, or renamed by a `use`) or has a
proc macro; or an item in use without being named (an item
macro other than `proptest!` and `quickcheck!`, a blanket impl, a `ctor` or
distributed-slice registration) writes a marked name. Names are bare, so a
shared name such as `new` also keeps credit.

When this rule removes an assertion, no related test calls the owner and none
keeps an oracle, the stages read as follows. With `reach: no` they are `no`, as
for a seam with no related test, so the uncalled-owner value start is kept.
Otherwise `observe` and `discriminate` read `unknown`, not `no`, so no new
`reachable_unrevealed` claim follows. The compact view reads the twelve
highest-ranked relations; when the rule leaves them with no oracle it reads the
rest, so it agrees with the full view. With `reach: no` the evidence record
never says that related tests reach the seam.

Proof: `proximity_test_with_no_call_path_lends_no_oracle`,
`proximity_test_that_may_run_the_owner_keeps_its_oracle`,
`raw_identifiers_on_a_mention_chain_keep_the_oracle`,
`a_use_by_another_spelling_keeps_the_oracle`,
`another_spelling_that_does_not_lead_to_the_owner_lends_no_oracle`,
`a_file_module_named_in_an_attribute_keeps_the_oracle`,
`a_source_discovery_skips_is_read_for_mentions`,
`include_in_any_position_keeps_the_oracle`,
`an_oracle_retained_past_the_compact_cap_keeps_compact_and_full_alike`,
`a_skipped_reading_unlike_the_keyed_one_is_not_stored`,
`a_skipped_module_named_without_its_items_keeps_the_oracle`,
`key_walk_reads_linked_indexed_text_without_doubting`,
`unreadable_skipped_sources_refuse_valid_full_cache_payloads`,
`portable_identity_follows_a_skipped_source`,
`a_skipped_source_edit_moves_the_cached_mention_reading`,
`analysis_only_doubt_still_moves_the_key_with_the_skipped_text`,
`denied_paths_are_named_and_other_read_errors_are_unknown`,
`a_directory_without_read_permission_is_a_stable_identity`,
`a_stable_skipped_source_doubt_is_reused_and_keeps_credit`, and the honesty
cases `rust_repo_exposure_call_free_proximity_lends_no_oracle`,
`rust_repo_exposure_call_free_proximity_keeps_a_function_value_oracle` and
`rust_repo_exposure_uncalled_sibling_not_promoted`.

## Owner-scoped tokens and self-computed expected values (#5830)

A token confirms observation only when the shared word can name the same
thing in the test. On a `return_value` or `field_construction` probe, three
kinds of token in the changed expression cannot:

- a name the owner's signature binds as a parameter;
- a name the owner binds with `let`;
- a numeric literal.

A test never holds the owner's binding, and a number in the changed
expression matches any test input with the same digits. Such a token
confirms observation only in an assertion that calls the owner, as
`tax(subtotal)` does for `fn tax(subtotal: i64)`. In
`assert_eq!(subtotal(3, 100), 300)` the words `subtotal` and `100` are
coincidence for a changed `subtotal * 8 / 100` in `tax`. A float literal
is one value: a digit run of the changed expression found inside a float
literal of the assertion (`100` in `100.25`) confirms only when that literal
equals, by value, a number the changed or removed expression spells
(`100.5`, `100.5f64`, `100.50`, `"100.5ms"`; `105.0` for a changed
`105 as f64`; the widened value for a changed `100.1f32 as f64`). So `100.0`
changed to `100.5` is not confirmed by a pin of `100.25` (#20083). A
spelling with no readable value is matched as text. When the changed float
literal is every version's returned value, a pin of any other float is
blind: the changed line is the diff's one replaced line in the owner (no
other line added or removed there, so no earlier exit was removed), the
owner is declared `-> f64` or `-> f32`, and the literal is either its only
exit (the whole tail, with no other return and no `?`) or the result of an
arm of the `match` that is the owner's whole body (the same pattern and
guard in both versions, and only literals, paths and negated literals in
the match, so no call or operator can reach the owner again through
another arm). The owner file, and every line the diff removes from it,
holds only attributes that rewrite no function body (`inline`, `must_use`,
lint levels, docs, `derive`, `cfg`, `test` and the other built-in
attributes listed in `attributes_inert`), since an attribute macro on the
owner, its `impl` block or an enclosing inline module may rewrite the
result. Then an `assert_eq!` of the bare
owner call against a float literal equal, at the owner's width, to neither
the old nor the new literal fails on both versions, or passes on both when
the call takes another arm. For the arm, the call must be spelled bare
(`rate(0)`, not `dbl::rate(0)` or `x.rate(0)`), the test must not shadow or
import another function of the owner's name, and `assert_eq!` must not be
rebound. Neither the owner-return pin nor the arm selection
confirms it (#20124). Field names,
called functions, methods and constants in the changed expression confirm
as before. The constructed field's own name confirms even when it is also a
parameter (`storage` in the shorthand `HirLet { storage }`), and an
assertion naming a test `let` bound from an owner call counts as calling
the owner, but only while the test never rebinds that name: a later `let`, a
destructuring pattern, a `for` variable or an assignment drops it (#6973), so
the assertion is not credited. A wildcard `let _ = tax(..)` discards the
result and binds no identifier: an unrelated `Some(_)` pattern in an assertion
cannot stand for that result. Named underscore bindings such as `_amount`
remain ordinary identifiers. A wildcard's type annotation cannot shadow a
value binding: `let _: amount = ...` preserves an earlier owner-result local
named `amount`, even when a type alias uses the same spelling. Effect families
keep their existing token rule.

A numeric literal that is one operand of a changed arithmetic value confirms
an assertion that calls the owner only as an input passed to that call, never
as the expected value (#18046). In `100 - dist(a, b) * 100 / len`,
`assert_eq!(100, similarity("", ""))` names the number the owner's early
`return 100` gives for empty inputs, not the tail's result, and that call
never runs the tail. `assert_eq!(tax(100), 8)` for `amount * 8 / 100` still
confirms through the input `100` (#5830). The folded value of a literal-only
integer expression confirms (`800` for `8 * 100`, #10479; its operand `100`
does not). The rule applies only when the changed text itself computes with a
binary arithmetic operator (`+ - * / %` with rustfmt spacing, outside strings
and comments, including a continuation line such as `* 100 / len`) and holds
no comparison. A bare or wrapped literal (`100`, `Some(100)`, `(100, 200)`, a
field initializer `y: 100,` beside a computed sibling field) still spells its
value, and a comparison (`x > 101`) keeps its literals as the boundary inputs
that flip it, so `assert!(!thr(101))` still confirms. Known limits: unspaced
operators, bit and shift operators, method forms (`.pow(100)`) and arithmetic
inside a comparison keep the earlier token credit. Other routes, such as the
owner-return and reached-tail pins, still credit an assertion they establish.

A read of a part of the returned value that the change does not feed is not a
read of the change (#22068). `Shape::new(self.width * 2, self.height)` changes
what `width` holds, so `assert_eq!(Shape::new(5, 2).grown().height, 2)` passes
on both versions, although its input spells `Shape::new`. When every use of the
owner's result in a comparison picks such a part, the names that comparison
shares with the changed line confirm nothing. The parts are the fields of a
struct literal, the elements of a tuple or tuple struct, and the arguments of an
inherent or free function whose body is only such a value, followed through at
most three constructors; plain setters (`self.height = height; self`) may
follow. The value must be what the owner returns, bare or in `Ok(..)` or
`Some(..)`. A part is picked by a field read, by a getter that uses `self` only
through parts the change does not feed, or by `map` with a closure that does the
same, also through one immutable `let`. In every related test, in its code and
in what its macros are given, each use of the result must pick such a part,
store the whole in an immutable `let` or drop it. A write, another call, a
closure, a destructuring `let` or the owner as a function value keeps the
earlier reading: ripr may be unable to credit the check that does notice the
change, and the withdrawn credit would have been the only one. For the same
reason the owner must be a free function or an inherent method that nothing but
the bodies of the related tests names, plain one-line `use` items aside. A
mention in other code, in a comment or in a string (a doc example, a serde
`default = ".."`) could let a test run it unseen, and so could a README taken in
by `include_str!`, an `include!` or a module whose file is not read. The
workspace may not mention `Drop`, `Deref` or a lazy static, the built type must
be declared exactly once, and the changed line must be the only one of the owner
that the diff changes. The changed text must be known neither to panic nor to
act later. It may hold names, fields, literals, a comparison with a literal,
`&&`, `||` and `!`, one sum or product with a number up to 16, `Some(..)` or
another variant around these, and a few methods of standard types (`len`,
`saturating_add`). The parts it feeds, and the parameters it passes through,
must be declared with numbers, `bool`, `char`, `String`, `str`, `Option` and
`Vec` alone, since letting go of an `Arc` or a `Sender` shows elsewhere. A sum
or product may overflow, so it also needs a workspace that names no 8- or 16-bit
integer, no time type and no `Add` or `Mul`, declares no `index`, `neg` or
`next`, and related tests with no attribute but `#[test]`. Those tests and every
workspace function they call, at any depth and the owner included, may then work
only with numbers written out in at most four digits: no constant, no cast, no
arithmetic but the changed step, no function used as a value, and no call of a
standard function beyond a short list that keeps numbers small. Anything else
keeps the earlier reading, because a test of any part sees a panic. A
constructor with statements, a macro and a trait getter also keep the earlier
reading, and so does a workspace that spells a name as `r#name`, has a function,
struct or import called `Some` or `Ok`, or, for a sum or product, gives a
constant a name with a lowercase letter or a leading underscore. Known limits: a
type whose own `PartialEq` leaves the changed field out still reads `exposed`, as
does a test that names a local like the owner, and code that ripr does not index,
such as a Git-ignored or `// @generated` test file, is not seen.
Proof:
`a_read_of_an_unchanged_part_does_not_confirm_the_change`,
`a_read_of_the_changed_part_keeps_the_credit`,
`a_result_the_test_carries_elsewhere_keeps_the_credit`,
`a_check_ripr_cannot_credit_keeps_the_credit_of_another`,
`an_owner_that_anything_else_runs_keeps_the_credit`,
`a_mention_or_a_drop_that_may_show_the_change_keeps_the_credit`,
`a_shared_value_the_change_lets_go_keeps_the_credit`,
`a_part_fed_through_a_type_keeps_the_credit`,
`a_part_built_by_another_item_of_a_functions_name_keeps_the_credit`,
`a_part_fed_under_an_unusual_name_keeps_the_credit`,
`a_finding_on_a_comment_line_is_read_without_a_crash` and
`a_changed_part_that_may_panic_or_write_keeps_the_credit`.

What a test passes the owner is not a read of what the owner returns
(#21840). A called function, type, field name or string that the assertion
spells only in the receiver, the arguments or the path of an owner call does
not confirm: `V::new` in `assert_eq!(V::new(1, u64::MAX).next(), None)` is
the test's own input beside a changed `Some(V::new(self.a, b))`. The same
holds for a number or constant that is the whole changed value (`Some(100)`);
one operand of a larger value (`subtotal * RATE`) still confirms as an input.
Outside those inputs, such as on the expected side, the name confirms as
before. When the changed text compares (`x > LIMIT`), what the test passes the
owner still confirms, because it names the boundary. The owner's parameter and
local names keep the rule above. The rule needs an owner that may return
without the changed line: another exit, a branch or a short-circuit operator
around or below the line, or a macro ripr does not know. Every call of any
other owner runs the change, so an input name confirms there unless the
untouched-part rule above applies. When all the
other exits give `None` or `Err` (`?`, `return None`), an assertion that
unwraps the result, or expects `Some(..)` or `Ok(..)` of it, shows that the
line ran, and an input name confirms too. Limit: when another exit returns a
plain value (`if n == 0 { return Deg(0); }`), a test that reaches the line
and names it only in its input (`Deg::new(370).0`) reads `weakly_exposed`.
Proof: `a_line_is_reached_unless_the_owner_can_leave_without_it`,
`only_an_unwrap_or_an_expected_some_shows_a_filled_result`,
`a_constructor_in_the_owner_call_input_does_not_observe_the_tail` and
`a_test_that_reaches_the_tail_and_pins_it_stays_exposed`.

Proof for the wildcard distinction:
`owner_binding_scan_never_treats_a_wildcard_as_a_bound_name` and
`discarded_owner_result_cannot_confirm_an_unrelated_wildcard_assertion`.
The public producer fixtures `wildcard_owner_discard` and `wildcard_owner_named`
retain one finding and an extracted assertion each. Their independent
RIPR-SPEC-0108 cases pin weak discarded-result credit and exposed named-binding
credit, including the related test identity. The discarded assertion accepts
both tax rates; the named assertion rejects the old nine-percent rate.

The owner-return pin (#4478) is then the path that credits an exact pin
such as `assert_eq!(sku_family("BOLT-M8"), "BOLT")`. Its return-path gate
now reads the owner's tail past a comment (`// SAFETY:` before an `unsafe`
block), so that pin still confirms once the parameter token no longer
does.

An `assert_eq!` whose one operand calls the owner, and whose other operand
calls a function that reaches the owner within six call hops (a
`#[cfg(test)]` helper such as `reference_tax` counts), computes its
expected value through the changed code (RIPR-SPEC-0035, self-computed
expected value). In `assert_eq!(invoice(3, 100), sub + tax(sub))`, where
`invoice` calls `tax`, both sides move with `tax`. Owner calls on both
sides count too when the identifiers and literals outside those calls are
the same (`assert_eq!(tax(250) * 2, 2 * tax(250))`); when they differ
(`tax(250) * 2` against `tax(250) + 8`), the assertion can pin the owner's
value and keeps its strength. Such an assertion never
confirms observation, and its probe-relative strength is at most `weak`, for
every family. Callers are found over indexed call facts, and a call counts
only when its own syntax can name the callee: a bare call or a lower-case
module path outside `std`, `core` and `alloc` for a free function;
`Type::name`, or `Self::name` or `self.name(` inside the same impl, for an
associated function. So `values.len()` never reaches an owner `Stack::len`.
On the expected side, a type-qualified call (`Money::new(8)`) reaches the
owner only through a caller in that type's impl; any other call matches a
caller by name alone, so a same-named function elsewhere can only withhold
credit. An expected side that is a literal, or that calls
only functions that do not reach the owner, keeps the assertion's strength.
A value bound from the owner in an earlier `let` is not followed. When no
test reaches the owner (reach ruled out), any `weak` infection, observation
or discrimination stage reads as unreached, like a `yes` stage, because a
test that never runs the owner activates, observes and discriminates
nothing. These
rules govern diff-mode reveal; repo exposure grading (`test_grip_evidence`)
does not apply them yet.

An equality that compares one stable value read with a copy of itself
(#13037) is not credited as a discriminator. Both operands must be the same
place, a binding with optional field or tuple-index projections (`b.0`,
`cfg.limits.max`), up to a leading borrow and trailing `.clone()`,
`.to_owned()` or `.to_vec()` calls (`assert_eq!(b.0, b.0.clone())`). An
operand with a call is not one value read twice (`counter.next()` runs twice
and can observe a state change), and a literal, index, macro or operator is
not a place, so those keep their reading. Spacing inside a place is ignored
(`b.0.clone ()`), but two adjacent words are not a place (`&mut x`). The
bracket and brace forms of a whole-statement `assert_eq!` or
`debug_assert_eq!` (`assert_eq![a, b]`) read like the parenthesized form.

This is a conservative heuristic, not a claim that such an assertion can never
fail. It passes for any value whose equality is reflexive and whose copy
preserves it, and ripr does not establish when that holds. Where it does not
(a float place that can become NaN, a hand-written `PartialEq` or `Clone`),
the assertion can discriminate and ripr underclaims it (#16227); the
`self_comparison_float_nan_stays_weak` fixture is that contrast, a test that
fails at runtime on the changed `x / x` and still reads weak. The reading
matches a self-computed expected value: probe-relative strength at most
`weak`, observation never confirmed, for every family, whether or not either
side calls the owner. The one exception is the #6692 clone-field pin, which
establishes the derived `PartialEq` and the hand-written `Clone::clone` it
tests: the owner-return pin has admitted `assert_eq!(recv.clone(), recv)`, so
that comparison keeps its credit. Proof:
`comparison_with_own_copy_is_weak_and_unconfirmed`, the
`collection_argument_computed_expected` fixture (row `exact_value` / `weak`),
`self_comparison_float_nan_stays_weak` and
`clone_field_pin_self_comparison_keeps_credit`.

Because the cap records what ripr did not establish, not a shown weakness,
the output says so. A `weak_assertion` row whose assertion is a self-comparison
explains that it compares a value with its own copy and that static analysis
did not establish that it discriminates the changed behavior, instead of the
generic "assertion too weak" sentence. When every strongest contributing row
of a `weakly_exposed` finding is such a row, the next step names that test and
says to verify the changed behavior with the test runner or assert against an
independent expected value, instead of the family's "strengthen the assertion"
template. The `miss` token, class and strength are unchanged. Proof:
`self_comparison_weak_row_says_not_established`,
`self_comparison_rows_name_what_was_not_established` and the two fixtures
above that read weak.

Proof: `owner_parameter_name_confirms_only_in_an_assertion_calling_the_owner`,
`a_type_qualified_expected_call_reaches_only_through_its_own_type`, the
caller-walk tests in `classifier/evidence.rs` (including the six-hop bound),
`return_path_gate_reads_the_tail_past_a_comment`, the
`owner_name_collision_helper_keeps_credit` control,
`numeric_literal_token_confirms_only_in_an_assertion_calling_the_owner`,
`a_pin_that_shares_only_a_digit_run_with_a_float_literal_is_not_exposed` with
its controls and the `rust_float_pin_digit_run_not_credited` fixture,
`a_pin_of_a_float_neither_version_returns_is_not_exposed` with its controls
and the `rust_float_neither_version_pin_not_credited` fixture,
`self_computed_expected_value_is_weak_and_unconfirmed`, the
`owner_parameter_token_coincidence`, `self_computed_expected_value` and
`self_computed_expected_helper` fixtures registered in the honesty corpus, and the
`checkout-tax-self-computed-expected` and `ledger-sku-variant-unsafe`
verdict-corpus rows.

### One owner value on both sides (#20712)

`assert_eq!(Size::mib(4).scaled(1_000_000), Size::mib(4).as_mb())` writes no
expected value: both sides are the same reading of one value the changed owner
built, so a wrong value reaches both and they stay equal. The assertion is
weak and unconfirmed when each side starts from the same call of the owner
with the same arguments, the owner is an associated function without a
receiver that returns its own type, and the rest of the two chains is the same
code: fields, and one method of the type whose body is one expression, written
out with its arguments (`scaled(1_000_000)` and `as_mb()` both read
`self.0 / 1_000_000`).

Two readings that differ keep their credit, because they can tell a wrong
value apart: `Deg::new(370).norm()` against `Deg::new(370)`,
`Size::kib(3).ceil()` against `.floor()`, `Pair::even(4).left()` against
`.right()`. So do different arguments, an operator beside the chain, a value
written on one side, and a chain with a step that is not read.

Proof: `one_owner_value_on_both_sides_pins_nothing`,
`two_different_readings_of_one_owner_value_pin_it` and
`a_written_value_or_a_second_field_still_pins_the_owner` in
`crates/ripr/tests/unobserved_change.rs`.

## File-backed snapshot with no committed expected file (#12189)

A file-backed `insta` assertion compares a value with a committed `.snap`
file. With no such file it fails on its first run, so it cannot be the
discriminator that would notice a wrong value. The repo-seam grader therefore
does not count that assertion as discriminating (the seam reads
`weakly_gripped`, as the field seam already did), but only when the absence is
certain:

- the assertion is the one `insta::assert_*snapshot!` call in the test's own
  body, unnamed or named by a string literal, on a macro whose first argument
  is a name (`assert_binary_snapshot!` is not resolved);
- an unqualified macro counts only when the file imports it from `insta` and
  no workspace Rust file defines a macro of that name (`macro_rules!`, any
  spacing around the `!`): a `#[macro_use]` definition in another file shadows
  the import (#12720);
- the test file has no `snapshot_path`, `glob!` or `INSTA_` text and the test
  is not case-driven;
- the workspace `.snap` listing is complete (readable, under its size limit,
  with every directory and file name valid UTF-8, and without a differing
  committed-history snapshot input) and no tracked
  `.snap` carries the test's snapshot name, allowing a module prefix, a `-N`
  counter and an `@suffix`.

Any other shape keeps its grade. An untracked `.snap` is not one CI sees
(#7708). The listing is part of the analysis cache key.

Proof: `snapshot_without_an_expected_file_cannot_close_the_return_seam`,
`an_untracked_expected_file_does_not_credit_the_return_seam`,
`a_committed_binary_snapshot_keeps_the_return_seam_credit`,
`a_non_utf8_name_makes_the_listing_unknown_and_never_demotes` (#12259),
`a_bare_snapshot_macro_defined_in_another_file_keeps_the_return_seam_credit` (#12720), the resolver tests in
`rust_snapshot_files/tests.rs`, and `rust_field_snapshot_missing_expected_not_promoted`
in the honesty corpus.

## A predicate assertion that discards the owner call's value (#14206)

A predicate probe needs no token confirmation (Part A leaves it out on
purpose), so any exact assertion in a reaching test confirmed it. That is
wrong when the assertion calls the changed function and then drops or masks
the call's value before comparing:

```rust
assert_eq!(Some(over(10)).is_some(), true);       // shape-only read of a wrapper
assert_eq!((over(10), 1).1, 1);                   // another tuple element
assert_eq!({ over(10); true }, true);             // block statement
assert_eq!(first(true, over(10)), true);          // argument a helper may ignore
assert_eq!(Some(true).unwrap_or(over(10)), true); // receiver decides
assert_eq!(false.then(|| over(10)), None);        // closure that may never run
assert_eq!(if true { true } else { over(10) }, true);
```

Each passes for either version of `over`. The `return_value` twin on the same
line already read `weakly_exposed`; the predicate finding read `exposed`.

Rule, for `ProbeFamily::Predicate` only. `owner_field_value_flow` reads the
assertion's compared operands (never its message arguments) and answers:

- `Absent`: no operand names a call of the owner, directly or through a name
  the test body binds exactly once with a plain `let`. Nothing changes; the
  rule has nothing to say about a test that reaches the owner another way.
  When several `let`s bind the name, the one read is the last immutable plain
  `let` before the assertion in the innermost block around it, so a `let` in
  a sibling block, a closure or a macro argument is not the binding
  (#20189). A pattern, `mut` or loop binding there gives no answer.
  A field of a record or tuple literal, written at the read or held by such a
  local (`let p = (over(10), 7);` then `p.0`), reads the part it selects.
- `Reaches`: the call's value reaches a compared operand. Nothing changes.
- `Masked`: an operand names the call and no listed shape carries its value.
  The assertion's strength relative to this probe is capped at weak, its row
  carries `observation_unconfirmed`, and when it is the selected oracle the
  discriminate summary says the assertion "discards or masks the call's
  value" and keeps the `(observation_unverified)` token.

Shapes that carry the value: the call itself and any method or field of its
result; parentheses, `!`, `-`, unary `*`, `&`, `as`, `?`, `.await`; a tuple,
array, `vec!`, struct literal, or uppercase-named constructor payload
(`Some(..)`), compared whole (also with `eq`, `contains` and the other
comparing methods) or taken out again with `unwrap` / `expect` /
`unwrap_or` / `unwrap_or_default` / `into_inner`, or read through `clone`,
`iter`, `collect`, `first`, `last`, `get`, `pop`, `next` and the like; a
selected tuple element (`(over(10), 1).0`); any operand of a comparison or
`&&` operator; the condition of an `if` and the scrutinee of a `match` or
`matches!`; a block's tail; a `format!` argument; the single argument of a
one-argument function call, `from`, `black_box`, `identity`, and `Box` /
`Rc` / `Arc` / `Cell` / `RefCell` `::new`; the argument of `eq`, `ne`,
`cmp`, `partial_cmp`, `contains`, `starts_with`, `ends_with`; and an
arithmetic operator whose result depends on the call. Multiplication by a
built-in integer-literal zero (`over(10) * 0`, `0 * over(10)`, including
parentheses, radix prefixes, underscore separators or an integer suffix) is
`Masked`, not value-carrying (#17872): for a built-in integer the product is
zero whatever the call returns. A nonzero literal, a non-literal multiplier,
and `0.0` keep the
arithmetic reading. This is a conservative syntactic gate with known
over-masking limits: the owner call still executes, so a panic or side-effect
difference between the versions is not distinguished, and overloaded `Mul`
or `PartialEq` or an unsuffixed `0` inferred as a float (NaN/infinity times
zero) may make the product non-constant even though credit is withheld.
Fail-open spellings such as `let z = 0; over(10) * z`,
`const Z: u32 = 0; over(10) * Z`, `over(10) * (0u32 as u32)`,
`over(10) * (-0i32)`, `over(10) * (1u32 - 1)` and `over(10) * 0.0` keep
their existing reading.

Async wrappers are containers (#20329). A one-argument call of `spawn`,
`spawn_local` or `spawn_blocking` (any path: `tokio::spawn`,
`tokio::task::spawn`, `tokio_test::task::spawn`), of `join_all` or
`try_join_all`, or of `iter` or `once` behind a `stream` or `tokio_stream`
path segment hands back a container around its argument's output, not the
output: a join handle that is a `Result` once awaited, a `Vec` of outputs, a
stream. So do the zero-argument future methods `now_or_never` and
`catch_unwind` on the call itself. Such a result is read like `Some(..)`:
compared whole it carries the value, `unwrap` / `expect` and the payload
macros take the value out, `collect` and `poll` keep it, and a shape-only
read is `Masked`:

```rust
assert_eq!(tokio::spawn(over(10)).await.is_ok(), true);    // joined, whatever it returned
assert_eq!(handle.is_finished(), true);                    // `let handle = tokio::spawn(over(10));`
assert_eq!(join_all([over(10)]).await.len(), 1);           // one output, whatever it is
assert_eq!(stream::once(over(10)).count().await, 1);
assert_eq!(over(10).now_or_never().is_some(), true);       // ready, whatever it returned
```

The names are matched by spelling and withhold only: a test's own
one-argument `spawn` helper reads as a container too. Known limits: `.ok()`
is not a payload-keeping method, so
`assert_eq!(tokio::spawn(over(10)).await.ok(), Some(true))` reads
`weakly_exposed`; a bare `iter(..)` or `once(..)` and a two-argument wrapper
such as `timeout(d, over(10))` (already `Masked` as a multi-argument call)
keep their existing readings. Proof:
`crates/ripr/tests/predicate_async_wrapper_masked.rs` through
`check_workspace`, the unit tests beside the reader, and
`fixtures/rust_predicate_async_wrapper_masked_spawn_is_ok`,
`fixtures/rust_predicate_async_wrapper_masked_stream_count` and the control
`fixtures/rust_predicate_async_wrapper_observed_spawn_unwrap`.

A test's own one-argument helper is read from its body (#20329). When the body
is one expression, the parameter itself or `Some`, `Ok`, `Err`, an array or
`vec!` around it (the parameter may be awaited), the call hands back that
container: `wrap(over(10)).is_ok()` is `Masked`, and `wrap(over(10)).unwrap()`
and `wrap(over(10)) == Ok(false)` reach. The helper has to be the only `fn` of
its name in the test's file, under the import rules of the ignored-argument
helper above. Any other body keeps the forwarding reading, since a helper may
choose the variant from the value (`if v { Some(v) } else { None }`).

An awaited `future.map(|_| ..)` or `.then(|_| ..)` drops the output, so it is
`Masked` unless the closure's body reads the owner again. Without the `.await`
the call may be `Option::map`, which keeps the variant. Proof:
`crates/ripr/tests/wrapping_helper_20329.rs`,
`fixtures/rust_wrapping_helper_shape_read` and the control
`fixtures/rust_wrapping_helper_value_read`.

Everything else that names the call is `Masked`, including either side of
`||`, a branch or arm body, a closure, an argument of a call with two or more
arguments, a method argument, and any other macro. The rule is fail-closed
only for an assertion that names the owner call: such an assertion keeps
`exposed` only on a listed shape. A masked assertion never removes credit
another assertion supplies.

Known limit: a helper that does use its second argument
(`assert_eq!(combine(1, over(10)), 3)`) now reads `weakly_exposed` for the
predicate finding, as its `return_value` twin already did. Binding the call
first (`let got = over(10);`) or asserting on it directly restores the
credit.

Static evidence only: `Reaches` says the syntax carries the value, not that
the test would fail on a wrong one.

Proof: `crates/ripr/src/analysis/classify/owner_value_sink.rs` unit tests,
`crates/ripr/tests/predicate_owner_value_masked.rs` through `check_workspace`
(every row of the issue's two tables plus the zero-scaled method call), and
`fixtures/rust_predicate_owner_value_masked_zero_scaled_method`.

## A shared name beside a discarded owner value (#17327)

A `return_value` probe is confirmed by a token match (Part A): an assertion
that shares an identifier with the changed expression. The token can name an
input of the owner instead of its result. For `Version::is_stable` changed to
`self.major >= 1 && self.pre.is_empty()`, this test read `exposed` and the
agent format reported `verify=complete_with_limits`, though it passes for
either version:

```rust
let v = version("1.2.3");
let _ = v.is_stable();      // the changed value is dropped
assert_eq!(v.major, 1);     // `major` is the receiver's field
```

A local the test names `major` (`let major = 1; assert_eq!(major, 1);`) is the
same coincidence.

Rule, for `ProbeFamily::ReturnValue` in a test related by `direct_owner_call`
whose body spells a call of the owner: a token match confirms observation
only when the assertion's compared operands name a call of the owner or a
local that may hold such a call's value where the assertion runs. An
assertion with no such connection keeps its strength, but its shared name no
longer clears `observation_unverified`, so the finding reads `weakly_exposed`
unless another assertion confirms it.

A call of the owner is `.owner(..)` on any receiver, a bare `owner(..)`, or a
path call qualified by the owner's type, `Self` or a lowercase module segment
(also with a turbofish). A local named like the owner (`let is_stable = 1;`)
or a same-named function of another type (`Other::is_stable(v.major)`) is not.

A local may hold the value when a store that starts before the assertion, or
sits in a loop that also holds it, takes from a source naming an owner call
or another such local: a `let` pattern from its initializer; an assignment's
place root from its right side; a method call's receiver root and any `&mut`
argument root from the call's arguments (`seen.push(v.is_stable())`,
`record(&mut r, v.is_stable())`); a `for`, `if let`, `while let` or `match`
pattern from its iterable or scrutinee; a closure parameter from the receiver
and arguments of the call the closure is passed to. A store after the
assertion (`assert_eq!(seen.len() as u64 + v.major, 1); seen.push(..)`) and a
parameter of a closure nothing feeds do not count. A body the parser cannot
read keeps today's reading; an assertion whose text the body does not hold
exactly once is read with every store counted.

The rule withdraws credit only where no data connection is visible. Whether a
connected operand really carries the value (a mask or discard inside the
assertion) is not judged here; for predicates that stays with the #14206
rule above. A first draft used that rule's `Absent` reading and flipped the
#5397 wildcard fixtures (`let value = score(1); assert!(matches!(value, 2));`),
because a macro operand hides the `let` from it.

Not covered, on purpose: a test that reaches the owner through a helper, an
operator or a trait method it never names. There the owner's value is not in
the test's hands, and an assertion on what the helper returns may carry it;
the token reading is unchanged. The predicate family keeps its own masked-value
rule (#14206) above.

Static evidence only: a visible connection says the syntax may carry the
value, not that the test would fail on a wrong one.

Proof: `crates/ripr/tests/return_value_discarded_owner_value.rs` through
`check_workspace`, and the honesty-corpus fixtures
`fixtures/return_value_discarded_shared_field_name` (must stay
`weakly_exposed`) and `fixtures/return_value_bound_shared_field_name_control`
(must stay `exposed`).

### A setter's parameter named like its field (#21911)

A changed line that writes a field of `self`
(`self.name = name.trim().to_string();`) shares the word `name` with every
assertion that spells it. In a test that calls the owner itself, such a token
match confirms observation only when the assertion may read the written field
where it runs. The test's statements are followed in order. A local may hold
the field after

- a call of the owner on it, or with it as a `&mut` argument;
- a store that takes from such a call or from another such local, as in the
  rule above, or a `write!` of one into a text;
- a call of the owner on a local that borrows from it mutably (`o` of
  `let o = v.last_mut().unwrap();`, `for o in &mut v` or
  `if let Some(o) = x.as_mut()`), or on a value that holds such a borrow
  (`Editor::new(&mut x)`);
- a call that takes such a local together with a `&mut` argument, which it may
  fill (`x.save(&mut out)`).

Such a local may hold the value itself, one that contains it, or a part of it.
So a member read of one is known to miss the write only for a field that the
owner's own struct declares beside the written one: `x.size` misses it, while
`app.opts.name` and `inner.name` may read it.

It no longer may after a plain statement of the same block binds the name
again (`let x = Opts::default();`) or writes the local or the field anew
(`x = ..;`, `x.name = ..;`). A branch, a loop and a closure only add. So these
read `weakly_exposed`: a read before the call, a read of a value the owner did
not write, of a copy taken before the call, of a value written again, of
another field only, of a local or a message that spells the parameter's name,
and a value compared with a clone of itself.

Kept as before, because the write may still be seen: a read through a getter,
the whole value, a call written inside the assertion, and a function of the
workspace that leads to the owner. A test that shares values (`Rc`, `RefCell`,
a lock, a static, `unsafe`) or uses a macro of its own keeps its reading, and
so does an assertion that is not one macro call on its line, or a test that
names the owner as a value (`let f = Opts::named;`) or through anything but its
type (`<Opts>::named(..)`), or that hands such a local to a call whose effect the
locals do not show (`sender.send(x)`, `x.save(&path)`, `x.save();`).

The rule only withdraws credit. Not judged here: a test whose input gives the
same field under both versions (`x.named("a")` above), a second call that
overwrites the first, and a setter whose parameter has another name than the
field, which has no token match to begin with.

Proof: `crates/ripr/tests/setter_field_read_21911.rs` through
`check_workspace`.

### A struct update that sets the changed field (#18807)

The same rule covers a `field_construction` probe on a field of the record
literal the owner returns, since the test sees that field only through the
call's value. Two parts of the compared operands never connect to the owner:

- the base of a struct update that sets every changed field itself (`..p` in
  `Point { lift: 1, ..p }` for `lift: 0` changed to `lift: 1`), because the
  update takes from `p` only the fields it does not name. The base must hand
  over one value's fields as they are: a local, or a call or method chain whose
  arguments are all literals (`origin_shift(3)`, `p.clone()`). A base that
  computes fields itself (`Point { x: p.lift, ..p }`) may copy the changed
  field into a kept one, so it is read as before;
- the parameters of a closure called on the spot, and the reads of them in its
  body (`(|p: Point| p.lift)(..)` reads the parameter, not the test's `p`),
  when no argument makes a call outside a cut base. A call-bearing argument
  may reach the owner through a helper (`Point::default()` in
  `fixtures/rust_field_construction_closure_operand_custom_default`, which
  keeps `exposed`), so its closure keeps the existing reading.

So `assert_eq!((|p: Point| p.lift)(Point { lift: 1, ..p }), 1)` and
`assert_eq!(Point { lift: 1, ..p }.lift, 1)` read `weakly_exposed` for both
probes, while `(|p: Point| p.lift)(p)`, `(|| p.lift)()` and an operand that
also reads `p.lift` keep `exposed`. An update that does not name every changed
field keeps today's reading. Text the parser cannot read is left as it is.

Proof: `crates/ripr/tests/return_value_discarded_owner_value.rs`, and the
honesty-corpus fixtures
`fixtures/field_construction_struct_update_overrides_changed_field` (must stay
`weakly_exposed`) and
`fixtures/field_construction_struct_update_closure_reads_owner_control` (must
stay `exposed`).

## Repo-scope owner-value masking (#15071)

The `predicate_boundary` and `return_value` seams on an unconditional
boolean tail consult the same
`owner_field_value_flow` owner for the whole returned value. `Masked` refuses
strong discrimination and caps the assertion's related-test strength at weak;
`Absent` and `Reaches` retain existing evidence. Both the full report and the
compact repo reading use this rule. An observing assertion beside a masked
one retains its own credit, regardless of assertion order.

For `over(qty)` returning `qty >= 10`,
`assert_eq!(Some(over(10)).is_some(), true)` leaves both seams weakly gripped;
`assert_eq!(Some(over(10)), Some(true))` keeps both strongly gripped. The
return seam follows the same rule because the discarded payload is precisely
the owner's returned value. The existing `BooleanBoundaryPin` selects this
scope for both seams. Other return shapes retain their own admission, including
explicitly polled futures and predicates whose tests observe a Result branch.
A literal `false` on either side of `&&` or a literal `true` on either side of
`||` forces the result and masks the owner value. The identity literals
(`true` for `&&` and `false` for `||`) carry the other operand’s value.
This is whole-owner value flow, not new field
projection or alias resolution. Static evidence only; no runtime claim.

Proof: the `repo_*` controls in
`crates/ripr/tests/predicate_owner_value_masked.rs`, and the regenerable
`rust_repo_owner_value_masked` / `rust_repo_owner_value_observed` honesty-corpus
cases. Their selectors cover both seams, and the public API tests require
exactly one predicate and one return seam.

## A predicate that sets one field of the returned record (#14562)

A predicate probe whose changed line is exactly one field initializer of a
struct literal (`big: n >= 10,`) changes only that field of the value the
owner returns. An assertion on another field of the same result passes for
either version:

```rust
assert_eq!(opts(10).retries, 3);                  // another field
let o = opts(10); assert_eq!(o.retries, 3);       // the same, through a let
assert_eq!(opts(10).summary(), 3);                // a method that may not read `big`
```

The `field_construction` probe on that line already read these as weak. The
predicate probe read `exposed`, because the #14206 reading above treats any
field or method of the owner call's result as carrying its value.

Rule, for `ProbeFamily::Predicate` when the owner's source line at the probe
is `name: <predicate>` with an optional trailing comma, and the owner declares
a plain named return type (`-> Opts`, `-> path::Opts`, `-> Self`) and builds a
literal of it (`Opts {` or `Self {`): `owner_field_value_flow` reads the owner
call as the whole record whose field `name` the change sets.

- Compared whole (`assert_eq!(opts(10), want)`, `opts(10).eq(&want)`, `ne`,
  `cmp`, `partial_cmp`), it reaches.
- `.name` on it reaches. From there the rest of the operand reads as before.
- `clone`, `to_owned`, `as_ref`, `as_mut`, `as_deref`, `borrow`, `deref`,
  `unwrap`, `expect`,
  `unwrap_or`, `unwrap_or_default`, `into_inner` and a payload-extracting
  `claims` macro hand the record back unchanged.
- `matches!(opts(10), pattern)` reaches only when the pattern names `name`;
  a `match` on the record is `Masked`, since its arms may destructure any
  field.
- Any other field (named or positional) and any other method is `Masked`,
  with the #14206 consequences: weak relative strength,
  `observation_unconfirmed`, and the "discards or masks the call's value"
  summary when it is the selected oracle.

Known limits:
- The record must be read off the owner call directly. A value that passes
  through a test-built container (`Some(opts(10)).unwrap().retries`) or a
  one-argument helper is read as #14206 reads it, without the field rule.
- A nested literal (`Outer { inner: Inner { big: n >= 10 } }`) reads
  `outer(..).inner.big` as `Masked`, an underclaim.
- "Builds a literal of it" is a text check: it does not confirm that the
  literal holding the predicate is the returned one. A mismatch can only
  mask credit, never add it.
- `matches!` reads a pattern that names the field without constraining it
  (`Opts { big: _, retries: 3 }`, a shorthand `big` binding) as naming it,
  so it still reaches.
- A destructuring `let Opts { retries, .. } = opts(10);` is not followed
  (#14206 follows only a plain `let name =`), so an assertion on `retries`
  keeps its earlier credit.
- An owner whose return is generic, a reference, a collection, an `Option`
  or `Result`, or `impl Trait` keeps the plain #14206 reading, including its
  credit for another field's read.

Static evidence only.

Proof: `a_kept_field_is_read_only_whole_or_through_that_field` in
`crates/ripr/src/analysis/classify/owner_value_sink/tests.rs`, and
`crates/ripr/tests/predicate_record_field_masked.rs` through `check_workspace`.

## A bare `assert!` on the changed bool field (#14701)

`assert!` takes a `bool`, so `assert!(opts(10).big)` is
`assert_eq!(opts(10).big, true)` and `assert!(!opts(9).big)` is
`assert_eq!(opts(9).big, false)`. The classifier still grades a bare `assert!`
as `relational_check` / weak, so a test that pins a changed bool field this
way left both findings on the line `weakly_exposed`. The `assert_eq!`
spelling already read `exposed`.

Rule, for a `field_construction` probe, or a predicate probe under the #14562
field rule, whose line sets field `name` of a record the owner returns
(`owner_returns_record`): the assertion counts as a pin of that field
(`bool_field_assertion`) when
- it is a single plain `assert!` invocation (not `debug_assert!`, not a
  path-qualified macro, and not a second macro inside it);
- its condition, after parentheses and at most one `!`, is exactly a field
  read `<record>.name`;
- `<record>` reads as the owner's whole returned record under
  `owner_field_value_flow` with `name` kept. That means the owner call itself,
  a once-bound plain `let` of it, or the record-keeping methods (`clone`,
  `unwrap`, `as_ref`, ...).

Because this reading grants credit, it is stricter than the #14562 masking
reader. The owner call must be the unqualified free call `owner(..)`; a path
(`rival::opts(..)`, `crate::opts(..)`), a turbofish, or a method of the same
name may be another function and does not pin; so does a call the test
shadows (a nested `fn opts` or a local `let opts = |n| ..`), a same-name
import, or a same-name function of the test's own package when the owner
lives in another. A `use` in the test's file that may bind the bare name
elsewhere also refuses the pin (`use_may_rebind_owner`): a rename to the
name, an import from below the crate root (`use crate::rival::opts`), a glob
below the crate root, or any explicit import of the name when the owner is
not in `src/lib.rs` or `src/main.rs`. A `self`- or `super`-rooted import
(`use super::*;`, `use super::opts;`) is admitted only in the owner's own file
and only when its `super` count equals the inline `mod` depth of the `use`, so
it names the owner's module (`mod tests { use super::*; }`); in another file,
or from a deeper inline module, it may name a parent module with a rival of the
same name, and an owner inside an inline module refuses it (`super::*` then
reads a file-level namesake). A
crate-root glob (`use crate::*;`) refuses unless the owner is at the crate root,
and a first segment the file binds itself (`mod rival`, `use super::rival;`) is
a local module, so `use rival::opts;` refuses. A followed `let` must be immutable and its initializer write-free (no
mutable borrow, however spaced, `as_mut` or `*_mut(..)`), the test may neither
assign through its name (`o.big = true`, `*o = ..`) nor take a mutable borrow
of it (`let alias = &mut *o;`), and no other pattern in the test
(`if let Some(o)`, `for o in`, a closure parameter) may bind it.

Known under-credit: a field the token reader cannot confirm (a short name
such as `ok`), or a read through `.clone()` that the field_construction
recognizer does not follow, can stay weak for one of the two findings. The
pin only raises strength; it never confirms observation on its own. The assertion must also pass the shared execution and macro-binding
admission (`OwnerPinSyntax::admits`), outside a `should_panic` test. The
family gate does not apply that admission to a bare `assert!` for these
probe families, so a shadowed `assert!` or one after `return` pins nothing.

Its kind stays `relational_check`. Only its strength relative to the probe
rises to strong, as the RIPR-SPEC-0197 bool owner pin's does. The same pin
satisfies the predicate's same-test boundary pairing. That pairing, for a
predicate on the changed bool field, refuses an assertion that reads the
owner's record through another field anywhere in its compared operands
(`owner_record_read_masked_anywhere`): `assert_eq!(opts("--verbose").retries, 3)`
feeds the boundary input but never reads the field the predicate sets, and
`assert_eq!((boundary.retries, opts("-v").verbose), (3, true))` reads it only
from a call on another input. Every expression inside the operand is read,
so a closure or branch the operand's own reading skips
(`opts("-v").verbose.then(|| boundary.retries)`) is refused too, and a local
bound by a `let` the reader cannot follow (bound twice, too deep) counts as
such a read (#14726). The usual caps still
apply: self-computed expected values, and #14206 masking. A condition that
compares (`opts(10).big == true`), combines (`&&`, `||`), negates twice,
calls a method, or reads the field through another field or a helper stays
weak.

Static evidence only: the assertion's polarity is not checked against either
version's value.

Known limit: a `field_construction` probe on a nested or unrelated struct
literal whose field shares its name with a field of the owner's returned
record (`Opts { inner: Inner { big: pred }, big: true }`) is credited by
`assert!(opts(10).big)`, exactly as `assert_eq!(opts(10).big, true)` already
was. The field rule matches the field by name, not by literal identity.

Proof: `a_bare_assert_on_the_kept_field_is_a_field_pin` in
`crates/ripr/src/analysis/classify/owner_value_sink/tests.rs`, plus `a_bare_assert_on_the_changed_bool_field_is_exposed`
and `a_bare_assert_on_anything_else_stays_weak` in
`crates/ripr/tests/predicate_record_field_masked.rs`.

## A literal-only assertion observes nothing (#14968)

An assertion whose compared operands hold only literals reads no runtime
value, so it cannot observe anything the changed owner does:

```rust
assert!(true); let _ = f(5);         // read weakly_exposed, now reachable_unrevealed
assert!(false); let _ = f(5);        // the same
assert_eq!(2 + 2, 4); let _ = f(5);  // the same
```

Before this rule, the single-assertion fallback (and the family match)
associated such an assertion with any probe its test reached, so a bare call
beside it read `weakly_exposed` with `observation_unverified`.

Rule, for every family. `assertion_compares_only_literals` reads the
outermost known assertion macro (`assert!`, `assert_eq!`, `assert_ne!`, their
`debug_` and `prop_` spellings, `ensure!`), never its message arguments, and
answers yes when every compared operand holds only numeric literals,
`true`/`false`, string or character literals and operators. Such an
assertion that is also a top-level statement (or the tail expression) of the
test body, at its own line, is unconditional: reveal drops it from the
assertions it credits. It supplies no oracle. A test whose only assertions
are such literals is listed with `assertion_not_observing`.

The dropped literal still counts toward the single-assertion fallback, so
dropping it never hands that fallback to an unrelated sibling assertion:

```rust
let mut s = S { v: vec![] }; s.add(5); let o = other();
assert!(true); assert!(!o.is_empty());      // side_effect stays reachable_unrevealed
let _ = g(2); assert!(true); assert_eq!(other(), 4);  // error_path stays reachable_unrevealed
```

Only a surviving assertion or implicit observer that reads the owner's
result is counted as in the test without the literal, so the literal does not
displace that reading. It reads the owner's result when its text, with
comments and strings masked, calls the owner by name, or names a test `let`
bound from an owner call (the shared sink-identity binding,
`oracle_binds_sink_identity`). Whether it is an assertion macro does not
matter, but a known assertion macro is read through its compared operands
only: a call in its diagnostic arguments
(`assert_eq!(other(), 4, "{:?}", g(9))`) runs only when the assertion fails,
so it reads nothing and the fallback stays with the dropped literal.

Invariant: an unconditional literal-only assertion never raises a test's
class, and never lowers it below the same test without it, except where that
no-literal reading was itself single-assertion fallback credit on a sibling
that neither calls the owner nor reads a binding bound from an owner call
(`assert!(!o.is_empty())` or `assert_eq!(other(), 4)` above, which read
`weakly_exposed` without the literal). There the test keeps the
`reachable_unrevealed` it had before this rule. "Reads a binding" is as the
shared binding authority resolves it: a name that any pattern in the test
rebinds, even in a nested scope, is not an owner binding, so such a read
fails closed to that same exception (see Known limits).

```rust
g(2).unwrap_err(); assert!(true);                   // weakly_exposed, as without assert!(true)
let _e = g(2).unwrap_err(); assert_eq!(1, 1);       // weakly_exposed
g(3).unwrap(); assert!(true);                       // weakly_exposed
g(2).expect_err(&format!("x")); assert!(true);      // weakly_exposed
assert!(true); assert!(g(2).is_err());              // weakly_exposed (predicate and error_path)
assert!(g(2).is_err()); assert!(true);              // weakly_exposed
assert_eq!(1, 1); assert!(g(2).is_err());           // weakly_exposed
let r = g(2); assert!(true); assert!(r.is_err());   // weakly_exposed
g(3)?; assert!(true); Ok(())                        // reachable_unrevealed, as `g(3)?; Ok(())`
```

A literal inside an `if`, `if let`, `match` arm, loop or closure is not
dropped. It runs only on a path the test's own read selects, so it keeps the
reading it had before this rule:

```rust
if let Ok(_) = g(2) { assert!(false, "2 must be rejected"); }  // weakly_exposed
match g(3) { Ok(_) => {} Err(_) => assert!(false), }           // weakly_exposed
```

Fail-closed toward the existing credit. Any identifier (a binding, a
constant, a call, a nested macro), a byte or raw string prefix, an unknown
macro or `assert_matches!`, an unparseable test body, or an assertion that
does not sit at a top-level statement of the test body at its own line (for
example one produced by a helper or macro expansion) leaves the assertion as
it was. So does a literal with a twin of the same squashed text on its line,
nested or not (`if let Ok(_) = g(2) { assert!(false); } assert!(false);`
stays `weakly_exposed`), since an assertion fact records only its line and
text. Dropping the literal never removes credit another assertion in the
test supplies (`assert!(true); assert_eq!(f(5), 7)` stays `exposed`).

Dropping the literal lowers a class, never the reach limitation the credited
reading named. A `weakly_exposed` proximity-only finding names a
RIPR-SPEC-0114 transitive or RIPR-SPEC-0117 macro witness (for example a test
a same-file `macro_rules!` generator emits), while a `reachable_unrevealed`
one admits only a cross-package witness (#10127). A finding that reads
`reachable_unrevealed` because every related test asserts nothing but
dropped literals keeps the weak reading's admission: it stays
`reachable_unrevealed` and names the same limit. A related test with no
assertion, or with any other assertion, keeps the #10127 rule, as does a
related-test list at its render cap. The same holds for the #3700 wrapper
error seam (a changed top-level `map_err` conversion, the shape
`wrapper_error_seam_expression` recognizes) whose related tests assert only
dropped literals reads `reachable_unrevealed` and keeps the
`wrapper_error_binding_unresolved` limitation and its typed next step,
instead of asking for an assertion the suite may already contain.

Known limits:

- An assertion on a test-local value that does not come from the owner
  (`let x = 3; assert!(x == 3); let _ = f(5);`) still reads `weakly_exposed`.
  Telling that apart from a value the owner wrote needs the test's data flow,
  not the assertion's text.
- A guarded literal whose guard reads nothing from the owner
  (`if cfg_flag { assert!(true) }`) keeps its earlier reading.
- A scoped rebinding of an owner binding
  (`let r = g(2); if let Some(r) = Some(1) { .. } assert!(true);
  assert!(r.is_err());`) reads `reachable_unrevealed` on the predicate probe,
  where the same test without the literal reads `weakly_exposed`.
  `oracle_binds_sink_identity` drops any name a pattern rebinds, without
  scope, so the surviving read is not counted as an owner read. This is fail
  closed; a scope-aware binder belongs to the shared owner, not this rule.
- A `?` alone gives no implicit credit (`g(3)?; Ok(())` reads
  `reachable_unrevealed`). Under the invariant above, `g(3)?; assert!(true);
  Ok(())` reads the same. Its earlier `weakly_exposed` came only from the
  literal.

Proof: `literal_only_assertions_are_recognized_and_reads_are_not` in
`crates/ripr/src/analysis/extract/oracles/arguments/tests.rs`, and
`crates/ripr/tests/literal_only_assertion_credit.rs` through `check_workspace`
(bare-call, owner-read, guarded-literal, implicit-observer,
owner-reading-assertion, scoped-rebinding, unrelated-sibling and same-line
twin rows), `owner_result_readers_call_the_owner_or_read_its_binding` in
`crates/ripr/src/analysis/classify/literal_assertion/tests.rs`, and
`a_test_generated_by_a_macro_naming_the_owner_names_the_macro_limit` with
`a_same_package_generator_limits_reachable_unrevealed_only_for_dropped_literals`
in `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs`,
`wrapper_error_binding_limit_names_map_err_error_and_return_families_only` in
`crates/ripr/src/analysis/language/rust/oracles/tests.rs`, and
`wrapper_error_retains_specific_guidance_for_proximity_reach` with
`unindexed_doc_assertion_prompts_inspection_without_credit_or_gap_claim` in
`crates/ripr/tests/unindexed_guidance.rs`.

## A constant of another pure function observes nothing (#15476)

A predicate probe needs no token confirmation (Part A), so any exact
assertion in a related test confirmed it, even one about another function:

```rust
fn smoke() {
    let _ = discount(50);              // the changed owner, result discarded
    assert_eq!(label(0), "zero");      // another function, constant arguments
}
```

The finding read `observe: yes` and `discriminate: yes` (agent `stages=`, the
JSON `ripr` object and `evidence_stages`), while the human card re-derived
"assertion missing". `label(0)` is the same value on every run whatever
`discount` does, so the assertion is a constant, like `assert!(true)`.

Rule, for every family, beside the #14968 literal rule. In a related test that
may supply the oracle and is tied to the owner by a reach relation (a direct
or helper call, not a name-only or same-file/module proximity relation), an
assertion that is an unconditional top-level statement of the test body (the
same position test as #14968) is dropped from the assertions reveal credits
when its compared operands (never its message arguments) are built only from
literals, `!`, `-`, parentheses, binary operators, and at least one call of a
plain function path (`label`, `crate::label`, `demo::label`, `super::label`,
no turbofish, type qualifier or raw identifier) on arguments of the same
grammar, where every called function
(`TransitiveReachIndex::assertion_calls_closed_constant`):

- is the only indexed function of its name, a free function, not the owner,
  and has no name path to the owner;
- is the function the assertion's call resolves to under the shared binding
  authority (`assertion_names_candidate` for a bare call; the targeted path
  reader and owner call identity for a qualified one), with no same-name
  import, cross-package namesake or test-local shadow of a bare name;
- has a body inside the closed primitive grammar of the opposite-kind check
  (#11552): its primitive parameters, literals, operators, `if` and `match`
  over them and closed enum values, with no call, binding, item, macro or
  non-literal pattern;
- returns a primitive or `&'static str` (with no item named `str` in its
  file), so the comparison runs no user code.

The dropped assertion counts toward the single-assertion fallback exactly as
a dropped literal does, and the #14968 invariant holds: it never removes
credit another assertion supplies (`assert_eq!(label(0), "zero");
assert_eq!(discount(201), 191)` keeps `exposed`). A test whose only
assertions are dropped constants is listed with `assertion_not_observing`;
the issue's example now reads `reachable_unrevealed` with `observe: no` and
`discriminate: no` on every surface, in agreement with the human card.

Fail-closed toward the existing credit. A binding, field, method call,
reference, nested macro or index in the operand, a helper that reads a
`static` or calls anything, an ambiguous or unresolved callee, implicit
dispatch toward the owner, or a nested position (an `if` the owner's value
selects) leaves the assertion as it was.

Known limits:

- A test related only by name or by file/module proximity keeps its listed
  oracle row, so a finding whose tests never reach the owner keeps its
  "No test reaches the changed owner" reading.
- A constant computed through a test-local binding (`let n = 0;
  assert_eq!(label(n), "zero")`) keeps its earlier credit; the rule reads the
  assertion's syntax, not the test's data flow.
- An assertion on another function that is not provably constant (a helper
  that reads global state, a method of a test-built value) keeps its earlier
  credit. Telling it apart from an observation of the owner's effect needs
  value flow the classifier does not have.
- The #14968 reach-limit carry-over (`asserts_only_dropped_literals`) reads
  only literal-only assertions; a proximity-only finding whose tests assert
  only dropped constants does not keep the weak reading's limit.

Static evidence only.

Proof: `closed_call_assertions_are_constants_only_on_literal_arguments` in
`crates/ripr/src/analysis/classify/literal_assertion/tests.rs`, and
`crates/ripr/tests/predicate_constant_assertion.rs` through `check_workspace`
(the issue's constant rows, an owner assertion beside a constant, and the
global-state helper and binding-argument controls). The fixture
`fixtures/predicate_constant_of_other_function` is registered in the
evidence-promotion honesty corpus as
`rust_predicate_constant_of_other_function`, so re-blessing its golden back to
`weakly_exposed` fails `cargo xtask check-evidence-promotion-honesty`.

## Test Mapping

- `crates/ripr/src/analysis/classify/reveal/tests.rs::return_value_whole_object_without_token_still_emits_observation_unverified`
- `crates/ripr/src/analysis/classify/reveal/tests.rs::side_effect_mock_observer_without_token_clears_observation_unverified`
- Strongest-oracle confirmation: the two fallible classifier tests named above
  and `fixtures/oracle_confirmation_mixed`, registered in the honesty corpus.
- Name-only relations: `name_only_test_cannot_supply_the_oracle_for_reach_from_another_test`
  and `fixtures/proximity_name_oracle_not_credited`, registered in the honesty
  corpus.
- Match-arm proximity confirmation: `match_arm_proximity_test_cannot_confirm_beside_reaching_test`,
  `fixtures/match_arm_proximity_confirmation_not_credited` and its control
  `fixtures/match_arm_proximity_wrapper_confirms`, registered in the honesty
  corpus.
- A predicate assertion that discards the owner call's value (#14206):
  `fixtures/rust_predicate_owner_value_masked_is_some`,
  `fixtures/rust_predicate_owner_value_masked_tuple_projection` and their
  control `fixtures/rust_predicate_owner_value_observed_payload`, registered in
  the honesty corpus (#14346).
- 9 new golden fixtures (see traceability.toml for the full list).
- `crates/ripr/src/analysis/classifier.rs` — 2 existing tests updated.

## Implementation Mapping

- `crates/ripr/src/analysis/classify/reveal.rs`:
  - `needs_token_confirmation(family)` new predicate.
  - `match_arm_variant_tokens(expression)` new helper for Part B.
  - `is_effect_family(family)` + `effect_observer_confirms(assertion)` new
    helpers for Part C.
  - `RevealAssertionAnalysis.observation_unverified` (renamed).
  - `RevealAssertionAnalysis.strongest_observation_confirmed` keeps confirmation
    on the assertion supplying the selected strength and kind.
  - `analyze_related_assertions` computes `observation_confirmed =
    has_token_match || (is_effect_family && effect_observer_confirms)`, except
    the direct collection StateWrite family (#4575) which requires the
    assertion's primary observed subject to be the mutated receiver.
  - `assertion_matches_probe_detail` receives `match_arm_variants` param.
  - `build_discriminate_evidence` updated message.

## CI Proof

- `cargo xtask goldens check`
- `cargo test -p ripr`

## Metrics

- `observation_unverified_downgrades_non_match_arm_to_weakly_exposed`: each
  blind fixture produces `weakly_exposed` with `observation_unverified` in the
  discriminate summary.

No tier change required. Honesty narrowing within the existing `usable alpha` Rust exposure loop.

### Expected-first collection operands (#18369)

`assert_eq!` does not order its operands, so an expected-first spelling observes
the same collection as the actual-first one. The direct collection observer and
the exact mutable field reader read the second operand as the observed side when
the first operand is an identifier-free literal (digits with an optional type
suffix, `true`/`false`, a `vec![..]` or array literal of such values) and the
second is not: `assert_eq!(vec![11], items)`, `assert_eq!(1, items.len())` and
`assert_eq!(vec![11], b.0)` grip like `assert_eq!(items, vec![11])`. Every
existing rule then applies unchanged to that operand (collection name, count
read, first-element read, field projection). An expected side that names any
identifier (`expected`, `EXPECTED`, `vec![items[0]]`, `other`) is not swapped,
two literals or two identifiers keep the actual-first reading, and `assert_ne!`
stays uncredited.

### Assertion-local implicit effect authority (#7794)

A known typed trait dispatch is not a test-wide observation receipt. Kind-only
credit requires the particular assertion to observe the dispatched literal
receiver's shared sink after dispatch. The bounded form supports one uniquely named same-file receiver type, one local
standard Rc/Cell or Rc/RefCell/Vec handle, a record literal sharing its clone,
an ordered empty loop/for_each/explicit-next loop or Add operation, and a
one-field derived PartialEq wrapper compared against a fresh literal expected
handle. Direct changed-field writes and one-argument direct reverse transfers
are supported only with a single written-field use in dispatch and a single
owner-parameter use, excluding shadowing and whole-self transfers. Competing
production writes cannot stand in for the changed effect. Unknown aliases, intervening handle uses, shadowing, custom
equality, inequality, deferred code, production macro calls/definitions, any
indexed workspace Drop implementation, receiver-type attributes and longer reverse transfers refuse this
exception. Reach, token/collection identity, opaque-macro authority and
direct/helper recorder admission remain separate. A refused assertion keeps
its own visible miss; an admitted assertion cannot lend it confirmation.

Receiver-independent expansion safety is scanned lazily once per immutable
classification run, borrowing indexed source bytes. The run memo stores the
workspace veto and receiver exclusion names; probes and candidate assertions
reuse those facts. Parse failures, unknown macros/attributes and Drop across
indexed files conservatively withhold the bounded exception, including when
they occur outside the receiver file. A `macro_rules!` definition counts as
unknown only where it can matter (#9407): it expands where it is invoked, and
every invocation must already be an unqualified allowlisted macro, so a
definition whose name is not on the allowlist is admitted, and so is
`#[macro_use]` on a file's top-level `mod` item, which only widens where those
scanned definitions are visible. A definition named like an allowlisted macro
may shadow it and still refuses; so do `#[macro_use]` on `extern crate` or a
nested module, and an invocation of any other macro nested in an allowlisted
macro's arguments (`assert!(hidden!())`), which the call check reads as
tokens. This is a workspace-wide unknown, not
general expansion or alias support. Token confirmation retains its independent
identity gates even when this kind-only exception refuses an assertion.

## A shared constant in a proximity-only test (#18943)

A `return_value` probe is confirmed by a token match (Part A). A crate constant
the changed expression uses (`MIB` in `self.0 >= MIB`) is not scoped to the
owner, so any related assertion naming it matched. That included a test related
only by `same_test_file` or `same_module` with miss `no_call_path`: its
assertion never calls or reaches the owner. The related-test relation keeps such
a test crediting strength when it calls any unindexed lowercase function
(`units.len()`), because that call may reach the owner through dispatch the
index cannot see. This example read `exposed`:

```rust
pub const MIB: u64 = 1_048_576;
pub fn is_at_least_mib(&self) -> bool { self.0 >= MIB }   // changed

#[test] fn mib_constant() {            // same file, calls nothing indexed
    let units = [1u64, 2];
    assert_eq!(units.len() as u64 * MIB, 2_097_152);
}
#[test] fn is_at_least_mib_smoke() { let _ = Size::mib(2).is_at_least_mib(); }
```

Rule, for `ProbeFamily::ReturnValue`: when another related test reaches the
owner by a call, a test related only by file or module cannot confirm
observation through a shared constant-like token (upper-case name such as
`MIB`, `MAX_ORDER`). Other shared names keep the same-file credit
(#4486, #9167): a lower-case token may be the owner's own name or a value a
same-file entry point carries to it. Its assertion keeps its strength but no
longer clears `observation_unverified`, so the finding reads `weakly_exposed`
unless another assertion confirms it. The summary then says the only assertion
naming the changed expression's items sits in a test that reaches nothing.
Convention identifies the constant (an upper-case token), not name resolution;
a constant spelled in lower case keeps today's reading (fail-open limit). The
rule uses the same opaque-macro allowances as the proximity strength rule
(#7763, #9167) and leaves shared-variant probes to their own gate (#6297,
#7063). Owner-call pins are untouched: they need a call of the owner, which a
proximity-only test does not make. A proximity-only test that names a call
path to the owner keeps its confirmation: it calls an indexed function with a
name path to the owner (a same-file helper or wrapper, as in
`assert_eq!(capped(30), LIMIT)` where `capped` calls the owner). Only that
positive evidence counts. An unindexed lower-case call (`units.len()`) is not
such a path, nor is an indexed helper with no name path to the owner, nor a
name walk that is blind to the path (implicit trait dispatch for an owner such
as `Default::default` or `Clone::clone`, a `macro_rules!` body naming the
owner, a chain past the transitive depth): a blind walk would admit every test.

Documented limits. When no related test reaches the owner by a call, the
established reading is unchanged. The helper allowance is keyed by name and
by call, not by what the assertion reads: a proximity test that calls a
reaching helper but asserts only on the constant, or calls a different function
sharing a reaching helper's name or the owner's own name (`String::new()` for
an owner `Size::new`), keeps the reading it had before this rule (fail-open,
unchanged). A test-only helper (declared inside the test module or under
`#[cfg(test)]`), a helper called through an import alias (`use super::check as
c`) or a local binding (`let c = check;`), and a helper that reaches the owner
only through a macro or a chain past the transitive depth are not named paths,
so such a test loses the constant-token confirmation (conservative:
`weakly_exposed` even where it asserts on the helper's result). A qualified
spelling (`Self::MIB`, `Size::MIB`) is the same constant name and is withheld;
a type name (`Size`) is not constant-like and is not covered.

The `predicate` family shares the confirmation path but is not extended:
its infection stage needs a test input matching the changed boundary, and a
constant boundary is never matched, so `self.0 >= MIB` stays `weakly_exposed`
(weak infection) with boundary inputs, assertions or neither. That is pinned by
the public-API tests; a future infection change that matches constant
boundaries must revisit the predicate gate.

Control: the same crate whose smoke test asserts
`assert!(Size::mib(2).is_at_least_mib()); assert!(!Size(1).is_at_least_mib());`
still reads `exposed`, as does a changed `mib` whose own test asserts
`Size::mib(2).0 == 2 * MIB` beside the same proximity-only `mib_constant`.

Static evidence only: a withheld confirmation says the syntax does not tie the
assertion to the owner, not that the test would pass for a wrong value.

### Repo exposure agrees (#19151)

`ripr check --mode ready --format repo-exposure-json` grades a seam through its
own grip path, so the withholding above did not reach it: the `is_at_least_mib`
and `Size::mib` `return_value` seams stayed `strongly_gripped` on the
proximity-only `mib_constant`. Acceptance: for a `return_value` seam, when
another related test reaches the owner by a call, an oracle of a test related
only by proximity (or by assertion affinity, a name match for a function owner)
whose operands share only upper-case constant names with the seam's expression
is not credited to the seam's stages. It applies the same constant-like rule as
the check path (`argument_fold::is_const_like`, the same assertion operand
text), the same opaque-macro allowances and the same named-call-path
allowance (a proximity-only test that calls the owner or an indexed function
with a name path to it, as in `assert_eq!(capped(30), LIMIT)` where `capped`
calls the owner, keeps its oracle); the owner's own parameters and
digit literals do not count as a confirming name (they confirm only an
assertion bound to the owner, which a proximity-only test is not). `mib_constant`
calls neither `is_at_least_mib` nor `Size::mib` and compares a value built from
`units.len()` with `MIB`, so after the change it supplies no oracle for either
seam and, with the only owner-calling test asserting nothing, both read
`reachable_unrevealed` rather than `strongly_gripped` (the check finding reads
`weakly_exposed`: it keeps the withheld assertion as a weak oracle). The
controls hold: a test that calls the owner and asserts its result keeps
`is_at_least_mib` `strongly_gripped`, and `assert_eq!(Size::mib(2).0, 2 * MIB)`
keeps `Size::mib` `strongly_gripped`. The honesty corpus pins both readings
on committed repo-exposure reports: `rust_repo_proximity_constant_token_withheld`
(`Size::mib` reads `reachable_unrevealed`, with `mib_constant` supplying no
oracle) and `rust_repo_proximity_constant_token_helper_path_grips` (the
named-call-path allowance keeps `clamp` `strongly_gripped`).

Documented limits of the repo reading. The named-call-path allowance is the
check path's, with its limits: a test-only helper (declared in the test module
or under `#[cfg(test)]`), a helper called through an import alias or a local
binding, and a function passed by path (`values.map(wrap)`) are not named
paths. `ripr check` keeps such a test's assertion as a weak oracle
(`weakly_exposed`); the repo seam drops the oracle, so with no other oracle it
reads `reachable_unrevealed` (conservative). The rule refuses only a
constant-name tie: a same-file assertion that shares no name with the seam
expression, or shares a method, field, type or owner-local name, keeps the
repo credit it had, where `ripr check` may withhold it (fail-open to the
earlier repo reading). An owner the name walk cannot follow is left to the
earlier repo reading: a test with no named call may still run it, and dropping
its oracle would publish a seam with no oracle where `ripr check` only weakens
the assertion (fail-open; `ripr check` withholds for these owners). The walk
is blind when the owner, or any function with a name path to it, is a trait
method the language calls without naming it (`From::from` run by `.into()`,
`Default::default`, `Display::fmt`; so a constructor that a `Display` impl
calls is included), when a `macro_rules!` body mentions the name of the owner
or of such a function as an identifier (a macro parameter spelled like the
owner counts, whether or not the macro calls it), or when the chain passes the
transitive depth. An inherent method that merely shares such a name (`Size::from`,
`Size::clone`) is not blind. The `predicate_boundary` seam on the same
expression is not covered. A constant named with one or two characters (`MB`)
is read like a longer one.

Two further shapes are covered (#19539). The compared operands are read from an
assertion macro written with the standard-library path (`std::assert_eq!`,
`core::assert_eq!`, `::std::assert_eq!`) or any delimiter (`assert_eq![..]`,
`assert_eq!{..}`). A non-constant name shared only with the message or format
arguments (`"Size conversion"`) is not a tie, so `mib_constant` with
`std::assert_eq!(units.len() as u64 * MIB, 2_097_152, "Size conversion")` is
withheld like the bare spelling. A constant named anywhere in the statement
(operands, message or format arguments) is the constant tie: an assertion whose
operands share no non-constant name with the owner and that names the constant
only in its message (`assert_eq!(units.len(), 2, "MIB units")`, or
`"{}", MIB`) is refused, bare or path-written. A macro under any other path is
not read and keeps the earlier repo reading. The same operand helper serves the
`ripr check` return-value confirmation, where the message likewise stops
confirming an owner token. The implicit-dispatch exemption is keyed on the
selected owner, not its bare name: a free function or an inherent method is
never dispatchable, since trait dispatch never selects it (`.into()` runs
`impl From<u64> for Size`, never an inherent `Size::from`), so `Size::from`
beside an unrelated `impl From<u64> for Other`, or beside `impl From<u32> for
Size`, is no longer treated as an owner the name walk cannot follow and reads
`reachable_unrevealed` when its only test reaches it through the trait call; a
test that calls `Size::from(2)` directly and asserts on it keeps its grip. A
trait-impl owner (`impl From<u64> for Size`) stands the rule down, and so does a
function on the name path to the owner that is itself a trait method. A trait
method that shares the owner's name (`impl Add for Meters { fn add(..) {
Size::add(..) } }` calling an inherent `Size::add`) is not read as reaching the
owner, because the bare-name graph cannot tell that call from an unrelated
`u64::add(..)`; such an owner reads `reachable_unrevealed`, a known limit on the
fail-closed side. The honesty corpus pins the
readings (`rust_repo_proximity_constant_token_path_written_macro_withheld`,
`rust_repo_proximity_constant_token_constant_named_only_in_the_message_withheld`,
`rust_repo_proximity_constant_token_unrelated_trait_method_name_withheld`, and
the control `rust_repo_proximity_constant_token_own_trait_impl_conversion_grips`,
which pins the trait impl `strongly_gripped` and the inherent seam
`reachable_unrevealed`).

A differently named trait method on the name path no longer stands the rule
down for a free or inherent owner when its text shows no way to run that owner
(#19631): every function of that name calls or mentions no other name on the
path (a helper passed as `apply(scale, x)` counts), invokes
no macro and holds no `use`, `type` or `as`, and mentions the owner's name only
in calls `T::name(..)` where `T` is neither the owner's type nor `Self`, and is
a primitive type (`u64::add(..)` in `impl Mul for Meters`) or a type with its
own inherent function of that name declared in the caller's module
(`Meters::add(..)`, which wins over any trait method). No workspace function of
the owner's name may call that name again or any name on the path. A method
call (`Size(n).add(..)`), `Size::add(..)` or `Self::add(..)` on the owner's
type, an alias of it, a same-named type whose inherent function sits in another
module, a type with no inherent function of the name, a path not called in
place (`let f = Size::add;`), a module path, a same-named function that leads
back to the owner, or a macro in the caller keeps the stand-down. A
module-level alias that shadows a primitive name (`use Size as u64`) is not
read; that is a known limit. The honesty corpus pins the reading
(`rust_repo_proximity_constant_token_other_type_trait_caller_withheld`).
