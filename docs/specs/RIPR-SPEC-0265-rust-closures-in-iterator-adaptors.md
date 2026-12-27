# RIPR-SPEC-0265: Rust closures in iterator adaptors

Status: proposed

Owner: product / analysis

Created: 2026-10-14

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #6502 (closure in an iterator adaptor reads as a gap)

Linked PRs:

- #7914

Support-tier impact:

- No tier change. The rules read one more owner shape on the existing
  Rust boundary, owner-return pin and propagation paths.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No schema version bump. No new oracle kind, strength, class or relation
  reason. The propagation witness gains one limitation label,
  `iterator_adaptor_owner_tail`, beside `constant_owner_tail`; no static
  limitation kind is added.
- Amends RIPR-SPEC-0231's owner-return pin (a closure in the tail no longer
  refuses it on this shape) and the RIPR-SPEC-0027 boundary reading of a
  closure binding.

## Problem

Three Rust verdict-corpus rows score `false_actionable`
(`grid-iter-exact`, `grid-iter-helper`, `grid-iter-table`). Each owner is
one closure in an iterator adaptor over a slice parameter, and real
mutants of the closure fail the tests:

```rust
pub fn count_positive(xs: &[i32]) -> usize {
    xs.iter().filter(|&&x| x > 0).count()
}

#[test]
fn counts_two_positive() {
    assert_eq!(count_positive(&[-1, 0, 3, 7]), 2);
}
```

ripr read the predicate `x > 0` as `infection_unknown` (the binding `x` is
"a local or computed value ripr cannot map to the related tests' inputs")
and the return value as `weakly_exposed`: the owner-return pin refuses any
tail with a closure, since a pin on some input may never run it, and the
propagation witness treats closure syntax as an opaque path.

The closure runs once per element of the parameter. When the test passes a
literal sequence, the elements are the values the binding takes, and a
non-empty sequence runs the closure.

## Behavior

### Scope: the admitted adaptor tail

An owner is in scope when its whole body is one tail expression

```text
P.iter().A(|PAT| E)            or            P.iter().A(|PAT| E).T()
```

and every condition below holds. Anything else keeps the pre-0265 reading.

- The body holds no statement, no `return`, no `?`, and no macro outside
  the non-returning list the owner-return pin already trusts. The owner is
  not `async` or `const`.
- `P` is a plain identifier parameter (no `ref`, `mut` or sub-pattern) of
  a slice-like type: `&[T]`, `&mut [T]`, `&'a [T]`, `[T; N]`, `&Vec<T>`
  or `Vec<T>`. Its `iter` is the slice's own, called with no arguments
  and no turbofish.
- `A` is `filter`, `map`, `any` or `all`, with no turbofish and exactly
  one argument, a closure.
- `A` and `T` form one of these pairs, each of which keeps every closure
  value in the owner's result, so a changed closure value changes what the
  owner returns:
  - `filter` + `count()`;
  - `filter` or `map` + `collect()` into a `Vec`: a `collect::<Vec<..>>()`
    turbofish, or no turbofish and an owner return type spelled `Vec<..>`
    (optionally `std::vec::` or `alloc::vec::`). Rules 1 and 2 read such a
    tail only while the owner's file binds no other item to `Vec` (a `use`
    renaming or naming it, a glob outside `std`/`core`/`alloc`, or a
    `type`, `struct`, `enum`, `union` or `trait` named `Vec`);
  - `map` + `collect()` into a `Result<Vec<..>, ..>` (same spelling rules,
    #9490): the first `Err` is the owner's result, and otherwise every
    closure value is kept in order. Rules 1 and 2 read such a tail only
    while the owner's file binds no other item to `Vec` or `Result`. Only
    an `Ok(..)` pin (or a `.unwrap()` of the call) reaches every element: an
    `Err(..)` pin stops at the first `Err`, so a test whose only pins are
    `Err(..)` is withheld under `rust_pinned_shape_unresolved` and the file
    binding `Ok` or `Err` as a value refuses the pin. A
    `filter` + `collect` into a `Result` is not read;
  - `map` + `sum()` (a `sum::<u64>()` turbofish is allowed) over an
    arithmetic `E`: no comparison, `!`, `true`, `false` or `as` cast;
  - `any` or `all` with no `T`.

  Every other pair is refused (fail closed): `map` + `count` ignores the
  closure value; `filter` + `sum` cannot tell a kept additive identity
  (`x > 0` on `0`) from a dropped one; `collect` into anything not provably
  a `Vec` (a `HashSet`, a `BTreeSet`, an alias, `_`) may lose order and
  multiplicity; `map` + `sum` over a comparison or cast folds `bool`s into a
  count; a bare `filter` or `map` returns a lazy iterator; a terminal with
  arguments, or any other terminal, is not read.
- The closure has one untyped parameter whose pattern is `x`, `&x` or
  `&&x` (no `mut`, `ref`, or destructuring), at most as many `&` as the
  adaptor hands (`filter` gives `&&T`, the others `&T`), and is not
  `move`, `async` or `static` and declares no return type.
- `E` evaluates every part on every call: it is not a block and holds no
  closure, `||`, `&&`, branch or loop keyword, `Option`/`Result`
  combinator, `?`, macro, `return`, `.await`, `async`, `yield` or
  `unsafe`. A bitwise `|` or `&` is allowed: it evaluates both operands.
  Every path in `E` is the binding or an `UPPER_CASE` constant, so the
  closure captures nothing else.

The binding read as an element of `P` is the binding with at most as many
`*` as the adaptor's reference layers minus the pattern's `&` (`x` for
`|&&x|` under `filter`, `**x` for `|x|`).

A **literal sequence** is an argument `&[a, b]`, `[a, b]`, `vec![a, b]` or
`&vec![a, b]` whose every element is one unsuffixed integer or float
literal (optionally negated), `true`, `false`, a char literal, or (#9490)
a plain string literal with no escape and no inner quote; a string is a
run element only: it never serves as a comparison boundary. `&[]` is the
empty literal sequence. A local (`&v`), a repeat (`vec![v; n]`), a range,
a call, a suffixed element (`3u32`), an escaped or raw string or a slice of
a literal (`&[1, 2][..]`) is not one.

A **run** of an owner call is the sequence the call passes `P`: the
argument itself when it is a literal sequence, or, when the argument is a
column of a RIPR-SPEC-0186 constant-row `for` table, one run per row whose
cell is a literal sequence. Any row that is not one makes the call
unreadable.

### Rule 1: the closure binding is an element of the parameter

A changed `predicate` probe whose expression is exactly `E` (whitespace
aside), with one operand the binding read as an element of `P`, reads the
other operand as the boundary. Its inputs are the elements of every run of
every related call:

- direct owner calls in related tests; or, when there is none, the calls
  of the resolved RIPR-SPEC-0159 helper chain's entry, where each hop
  passes its caller's own parameter for `P` unchanged (no macro hop, no
  rebinding, no shadowed entry call).

When some related call is unreadable, or none exists, the rule does not
apply and the pre-0265 reading stands: the binding is an operand ripr
cannot map, so infection stays unknown.

With every run read, the boundary's value must be visible (a literal or a
same-file constant declared once); otherwise infection is unresolved and
names the boundary. A run **reaches the boundary** when some element
equals it and, for `any` and `all`, the closure's current value on every
other element of the run is the non-deciding one (`false` for `any`,
`true` for `all`), so the boundary element decides the result. An element
the comparison cannot be evaluated on counts as deciding. When some run
reaches the boundary, `x == b` is an observed value and infection reads
yes. Otherwise the missing discriminator `x == b` names the observed
element values (or says every call passes an empty sequence, so the
closure never runs), and the finding stays a gap.

The RIPR-SPEC-0186 same-test pairing reads the same runs: an admitted
discriminating or owner-pinned assertion pairs with the boundary when one
compared operand (an `assert_eq!`/`assert_ne!` side, or the `assert!`
condition with at most one leading `!`) is exactly one whole owner call
whose argument for `P` has a run that reaches the boundary, read
directly, through a table column, or, for an assertion borrowed from a
test-local check helper, at each eager call of the helper in the test.
An owner call inside a larger operand (`pos(&[0, 5])[1]`, `.len()`,
`.is_empty()`) observes only a projection of the result and never pairs,
and a `let`-bound owner result is not read on this path (fail closed).
Pairing reads only a literal boundary: a constant boundary (`x > LIMIT`)
may be observed by activation but is never paired (fail closed).

### Rule 2: the owner-return pin through the adaptor

A changed `return_value` probe whose expression is the whole admitted tail
establishes the owner-return pin's adaptor gate. A pinned assertion that
passes every other RIPR-SPEC-0231 pin gate is admitted only when the
pinned owner call evaluates the closure at least once: its argument for
`P` is read as runs (directly, through a constant-row table column, or,
for a borrowed helper assertion, at the helper's eager calls in the test),
every run is readable, and at least one run is non-empty. An empty literal,
or any argument ripr cannot read, refuses the pin.

When the closure body `E` is one comparison of the binding against a
literal boundary, the `return_value` probe on the whole tail pairs under
rule 1 exactly as its `predicate` twin does (#17961): the exact return
pin runs the closure, but it cannot tell the old comparison from the new
one unless a pinned call feeds an element on the boundary. Without such
a call the tail finding reads `weakly_exposed` with the
`same_test_pairing_missing` reason, beside the predicate finding. An
arithmetic or otherwise non-comparison `E` keeps the rule-2 reading
above.

Rule 2 extends to a changed `return_value` tail outside the admitted
adaptor shape that walks a slice-like parameter (`P.iter()`,
`P.into_iter()`, `P.iter_mut()`). A pinned assertion whose call passes only
an empty literal sequence for `P` is refused: the walk visits nothing, so
the changed tail cannot show on that input (#9444,
`shape-const-generic-empty-only`).

### Rule 3: propagation through the adaptor

The admitted tail is the owner's whole body, so its value is what the
owner returns:

- a `return_value` probe that is the whole tail completes a
  `DirectReturn` witness on the tail's line, as a constant owner tail
  does, with limitation `iterator_adaptor_owner_tail`;
- a `predicate` probe that is `E` flows to a `ReturnValue` sink at the
  tail.

Whether a test's input runs the closure is rules 1 and 2's question, not
this edge's.

Outside the admitted tail, the propagation witness still reads closure
syntax as an opaque path. Only code counts as closure syntax: a `|` inside
a string, character literal or comment does not, and neither does a binary
`||` that follows an operand (`verbose: flag == "-v" || flag == "--verbose"`,
#14326). A `||` after an opening bracket, an operator, `,`, `=`, a label or
a closure-opening keyword (`move`, `mut`, `async`, `return`, ...) still
opens a closure and keeps the witness opaque. An operand spelled as a raw
identifier such as `r#move` reads as its keyword and keeps the witness
opaque: a missed credit, never a false one. A closure statement that starts
right after a block `}` or an attribute `]` is a known reading limit.

### Rule 4: a spawned thread's closure

A changed `return_value` probe whose expression is the owner's whole tail
`std::thread::spawn(move || e).join().unwrap()` (a zero-parameter closure,
the fully qualified `std::thread::spawn` path, and exactly `.join().unwrap()`
after it) establishes the ordinary owner-return pin. The closure runs once on
every call and the join returns its value, so the tail evaluates like a
plain tail whose value is `e`; the closure's own `||` is not a short circuit.
The change is read inside `e`, so a branch, short circuit, block or macro in
`e` keeps the earlier reading, as do `thread::spawn` (a path `use` could
rebind), `unwrap_or`, and any operator applied to the join (#9490).

### Rule 5: a returned closure applied in the pinned expression

A changed `return_value` probe whose expression is the owner's whole tail
`[move] |a, b| e` (one closure, no statement before it, parameters that are
plain identifiers, and a body `e` that reads only the closure's parameters,
the owner's parameters and constants, with no branch, short circuit, `?`,
`return`, macro, block or nested closure) establishes the owner-return pin
when the test compares the closure applied inline: `owner(args)(args)`. The
application runs the closure exactly once, on the literals written there.
The pin is read only when every argument of the owner call and application
is a plain numeric literal, nonzero and pairwise different by value. A name
such as `_2` is an identifier. Argument spelling alone does not establish
discrimination: the complete closure body is evaluated with those inputs.

The bounded body grammar is literals, parameters, same-scope uppercase literal `const`
reads, parentheses, unary minus and binary `+`, `-`, `*`, `/`, `%`, with one to
eight binary operations and depth sixteen. All parameters, the `Fn`,
`FnMut` or `FnOnce` signature and the result must name the same unshadowed
fixed-width primitive integer type or `f32`/`f64`. Calls (including uppercase
callees), methods, casts, fields, qualified/imported constants, computed
constants, pointer-width types and other unmodeled forms keep the earlier
reading. Constants come from the owner's lexical item scope; a closure
parameter shadows a same-named owner parameter. Unknown primitive authority
or generic binding also keeps the earlier reading.

For each binary node, replace only its operator with each other member of
`+ - * / %`, retaining operand order and AST grouping, and evaluate the whole
result again. Credit requires a different final value for every replacement.
Integer widths and signed division/remainder follow the declared primitive;
`f32` rounds at each operation. Overflow, division by zero, a non-finite
result or another unestablished evaluation withholds credit, including for a
replacement: no runtime overflow/panic profile is assumed. This is bounded
static arithmetic evidence, not a claim about every possible mutation.

Thus `(2)(3)` credits `n + x` and `n + x * TWO` with literal `TWO = 2`, while
`n * x` at `(5)(1)` and `(5)(-1)`, `n - x` at `(4)(2)`, and
`n + (x - OFFSET)` at `(2)(3)` with `OFFSET = 3` keep the earlier reading.
A closure bound to a variable and called later, a non-literal call argument,
a partial application and other operand shapes also keep it (#9490).

The exact assertion must observe the applied owner result. An overwritten or
shadowed result, a replaced closure, a same-name rival assertion, or an
assertion inside an uninvoked closure keeps the earlier reading, and a shared
owner or closure parameter name in an assertion cannot replace the admitted
pin, including when the numeric model is unestablished.

### Decisions

1. **Literal sequences only.** Adopted: an element is read only from a
   literal sequence spelled at the call or in a constant-row table.
   Rejected: following `let v = vec![..]` bindings, which needs the
   mutation and aliasing scans the table reader already performs for its
   own shape.
2. **Short circuits are evaluated, not assumed.** Adopted: for `any` and
   `all`, a boundary element counts only when every other element's
   current value cannot decide the result. Rejected: counting every
   listed element, which credits `any(|&d| d > 30)` tested with
   `&[31, 30]`, where the walk stops at `31` and `d >= 30` survives.
3. **Every related call must be readable.** Adopted: one unreadable call
   keeps the boundary unresolved, since it may sit on the boundary.
4. **Only consumers that keep every closure value.** Adopted: an explicit
   allow-list of adaptor/terminal pairs. Rejected: admitting any listed
   adaptor with any listed terminal, which credits `map(|&x| x > 0).count()`
   (the count ignores every closure value), `filter(|&&x| x > 0).sum()` (a
   kept or dropped `0` sums alike) and a `collect` into a set (`{false,
   true}` for both `>` and `>=`).

## Required Evidence

- Unit tests pin the scope, literal sequences, the pin's non-empty rule,
  the element boundary and the short-circuit rule.
- On the Rust verdict corpus, `grid-iter-exact`, `grid-iter-helper` and
  `grid-iter-table` move from `false_actionable` to `ideal`; no row becomes
  `false_exposed`. Unreadable property inputs must not supply activation or
  return-value credit.

The original iterator slice retained the prior `grid-iter-property` result.
The later returned-comparison input guard instead keeps both findings
`infection_unknown`, changing that case from `gap` to `limited`. This is one
reviewed loss of useful gap advice: the age-40 repeat-vector property still
misses the surviving age-18 boundary mutant. Retain this bounded limitation;
`limited` does not establish test adequacy or boundary coverage. Its recorded
truth stays `partially_discriminated`, and it does not belong in the
`discriminated` missed-credit ledger. Remove the deferral when authenticated
local/repeat-vector element transfer and same-test boundary observation support
this subject, preserving empty-run, shadowing, reassignment, unknown-value and
unreadable-call refusals. Expected observations must be regenerated through the
normal corpus producer after verifying the selected candidate; changing those
observations does not change the runtime truth or qualify a release.

## Non-Goals

- Other adaptors and consumers: `fold`, `flat_map`, `filter_map`, `find`,
  `position`, `take_while`, `max_by_key` and the rest keep the pre-0265
  reading, as do the refused pairs (`map` + `count`, `filter` + `sum`,
  `map` + `sum` over a comparison or cast, and `collect` into anything not
  provably a `Vec`).
- Closures that capture another local or parameter, closures with a block
  or conditional body, and nested closures.
- Receivers other than an owner parameter (`self.items.iter()`,
  `xs.to_vec().iter()`), `into_iter`, `iter_mut`, and owners with any
  statement before the tail.
- Equivalence judgment: a run that reaches the boundary is an observed
  input, not a claim that every boundary mutant is killed.

## Acceptance Examples

1. `xs.iter().filter(|&&x| x > 0).count()` with
   `assert_eq!(count_positive(&[-1, 0, 3, 7]), 2)`: the return value reads
   `exposed`; the predicate observes `x == 0` and reads `exposed`.
2. `days.iter().any(|&d| d > 30)` checked through a test-local helper
   `check_overdue(days, want)` asserting `assert_eq!(any_overdue(days),
   want)`, called with `(&[31], true)` and `(&[30, 2], false)`: the return
   value and the predicate read `exposed` (`30` decides the second run).
3. `xs.iter().map(|&x| x * 2).collect()` tested by a constant-row table
   `[(&[], vec![]), (&[1], vec![2]), (&[3, 5], vec![6, 10])]`: the return
   value reads `exposed`.
4. As example 1 with only `assert_eq!(count_positive(&[3, 7]), 2)`: the
   predicate reads `weakly_exposed` with the missing discriminator
   `x == 0` (observed `3, 7`), and the return value reads
   `weakly_exposed` beside it with the `same_test_pairing_missing`
   reason (#17961): no pinned element sits on the boundary, so the exact
   count pin cannot tell `x > 0` from `x >= 0`.
5. As example 1 with only `assert_eq!(count_large(&[]), 0)` on
   `filter(|&&x| x > 100)`: the pin refuses the empty slice, so the return
   value reads `weakly_exposed`; the predicate reads `weakly_exposed` with
   the missing discriminator `x == 100` (the closure never runs).
6. `ages.iter().filter(|&&a| a >= 18).count()` tested only through
   `let ages = vec![40; n]` in a `for n in 1..10` loop: the rule does not
   apply; the predicate stays `infection_unknown`.

7. `xs.iter().map(|s| s.parse::<u32>()).collect::<Result<Vec<_>, _>>()`
   with `assert_eq!(parse_all(&["1", "2"]), Ok(vec![1, 2]))`: the return
   value reads `exposed`. With `&[]`, or when the owner's file declares
   its own `Result`, it keeps the pre-0265 reading (#9490).

8. `std::thread::spawn(move || 2 * x).join().unwrap()` with
   `assert_eq!(doubled(5), 10)`: the return value reads `exposed`. With
   `if x > 0 { 2 * x } else { 0 }` in the closure, or the unqualified
   `thread::spawn`, it keeps the earlier reading (#9490).

9. `fn make_adder(n: i32) -> impl Fn(i32) -> i32 { move |x| n + x }` with
   `assert_eq!(make_adder(2)(3), 5)`: the return value reads `exposed`. With
   `make_adder(0)(7)`, `make_adder(2)(2)`, a variable argument, or the closure
   bound to a name and called later, it keeps the earlier reading (#9490).

## Test Mapping

- `crates/ripr/src/analysis/classify/owner_pin/closure_adaptor.rs`: the
  scope, the admitted adaptor/terminal pairs, literal sequences,
  helper-call runs and the short-circuit run rule.
- `crates/ripr/src/analysis/classify/owner_pin/tests.rs`: rule 2 through a
  direct call and a constant-row table, and the owner-side refusals.
- `crates/ripr/src/analysis/classify/activation.rs` tests: rule 1's
  observed, missing, short-circuit and unreadable readings.
- `crates/ripr/src/analysis/classify/boundary_pairing.rs` tests: rule 1's
  same-test pairing, including the constant-boundary refusal, and the
  whole-tail `return_value` re-reading (#17961), pinned end to end by
  `fixtures/rust_closure_adaptor_tail_boundary_far` (stays
  `weakly_exposed`) and
  `fixtures/rust_closure_adaptor_tail_boundary_on_boundary_control`
  (keeps `exposed`) in the evidence-promotion honesty corpus.
- Rule 2 through a turbofish owner call (#15555), end to end in the same
  corpus: `fixtures/rust_turbofish_empty_walk_no_promote` (an empty slice
  stays `weakly_exposed`) and
  `fixtures/rust_turbofish_walk_on_boundary_control` (an element on the
  boundary keeps `exposed`).
- `crates/ripr/tests/pinned_shape_limit.rs`: rule 4's credited pin and its
  keeping controls (branch or short circuit in the closure, unqualified
  path, `unwrap_or`, an operator on the join).
- `crates/ripr/tests/returned_closure_pin.rs`: rule 5's credited pin and its
  keeping controls (zero, repeated and non-literal inputs, an unapplied
  closure, a branch in the closure), effective arithmetic/capture collisions,
  typed primitive authority, qualified owner identity and result attribution
  (overwritten, shadowed, replaced, rival and uninvoked-closure assertions).
- `crates/ripr/tests/iterator_adaptor_propagation.rs`: rule 3 through
  `check_workspace`, and the `map` + `count` refusal.
- `crates/ripr/src/analysis/classify/propagation_witness/tests.rs`
  `logical_or_is_not_closure_syntax`: rule 3's closure-syntax reading,
  logical-or operands against closure openers.
- `fixtures/rust-verdict-corpus`: examples 1 to 3 (`grid-iter-exact`,
  `grid-iter-helper`, `grid-iter-table`), 4 (`trap-iter-boundary-missing`),
  5 (`trap-iter-empty-slice`), 6 (`grid-iter-property`) and 7
  (`shape-collect-result-short-circuit`), 8 (`shape-thread-join-result`) and
  9 (`shape-closure-returned-adder`).

## Implementation Mapping

- `crates/ripr/src/analysis/classify/owner_pin/closure_adaptor.rs`:
  `adaptor_tail_of`, `admitted_consumer`, `literal_sequence`, `argument_sequences`,
  `pinned_call_runs_closure`, `AdaptorTail::run_reaches_boundary`.
- `crates/ripr/src/analysis/classify/owner_pin.rs`:
  `ReturnPathGate::Adaptor` in `OwnerReturnPin::establish` and `admits`;
  `spawn_join_body` in `return_path_gate_from` (rule 4).
  `ReturnPathGate::ReturnedClosure`, `owner_pin/returned_closure.rs` and
  `owner_pin/returned_closure/arithmetic.rs` (rule 5).
- `crates/ripr/src/analysis/classify/activation.rs`:
  `adaptor_element_view`, `element_boundary_discriminator`,
  `element_boundary_observations`.
- `crates/ripr/src/analysis/classify/boundary_pairing.rs`:
  `adaptor_element_boundary`, `loan_pairs_boundary_element`.
- `crates/ripr/src/analysis/classify/propagation_witness.rs`:
  `constant_tail_witness`; `crates/ripr/src/analysis/classify/flow.rs`:
  `predicate_flow_sinks`.

## Metrics

- `rust_iterator_adaptor_mismatch`: acceptance examples whose observed
  reading differs from this spec. Target: zero.

Returned-closure changes require the admitted applied owner pin before token
matching can confirm observation. A shared owner or closure parameter name in
an assertion cannot replace that pin, including when the numeric model is
unestablished.
