# RIPR-SPEC-0186: Same-test pairing for boundary-class probes

Status: proposed

Owner: product / analysis

Created: 2026-09-29

Linked proposal:

Linked ADRs:

Linked plan:

Linked issues:

- #4828
- #5027 (shared execution admission before pairing)
- #6668 (argument must be the boundary literal, not merely contain it)
- #6482 (an assertion borrowed from a test-local check helper pairs through
  the helper's call)
- #7004 (post-`let` mutation voids a bound boundary name)
- #20121 (a destructuring assignment, or `clone_from` on a `let mut` local,
  voids it too)
- #20144 (a written binding stays in scope; a block ends at its brace)
- #20227 (a pattern `let`, a `for` or `if let` pattern and a closure
  parameter hide the boundary binding of the same name)
- #7042 item 4 (newline-split reassignment still voids)
- #7042 items 1–3 (assertion-position liveness, whole-body comment mask,
  nested-block scope for voiding)
- #19638 (a same-named rival's call supplies no boundary input of an
  associated owner)
- #19647 (a method call on another type supplies no boundary input of a
  method owner)
- #22672 (a method's named constant pairs like its number; a binding of another
  type pairs with nothing)

Linked PRs:

Support-tier impact:

- Honesty fix only. Narrows a false `exposed` on predicate probes. No support-tier
  change. Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- No schema version bump. The discriminate summary for the split case is text
  only (`same_test_pairing_missing`); not a new JSON field.

## Problem

A predicate probe can read `exposed` when no test discriminates the boundary.
One test calls the owner at the boundary without asserting. A different test
asserts exactly, but only far from the boundary:

```rust
pub fn gate(input: u32) -> bool { input >= 10 }

#[test] fn boundary() { let _ = gate(10); let _ = gate(9); }
#[test] fn far() { assert_eq!(gate(100), true); }
```

Infection credits "related test input at the changed boundary" from `boundary`.
Discrimination credits the strong oracle from `far`. Nothing requires those
signals to come from the same test, or from the same owner call. The mutant
`>=` → `>` still passes both tests.

#4486 covers a proximity-only test supplying the oracle. #4574 / #4715 cover
test-side helper credit. #4760 covers bare-name method relation. This spec is
only the split between a real boundary input and a real oracle on different
tests or different calls.

## Behavior

For a `predicate` probe, `exposed` requires one related test that both:

1. feeds a boundary input to the changed owner, and
2. holds an admitted discriminating oracle on that call's result.

For the bare equality subset in RIPR-SPEC-0197, pairing uses the same parser-backed
execution admission as reveal. A refused boundary equality cannot pair with an
admitted far-input oracle, within one test or across tests. Original assertion
cardinality is retained; a filtered clone cannot create a singleton fallback.

Otherwise the finding reads at most `weakly_exposed`. The discriminate stage
is `weak` and its summary names `same_test_pairing_missing`.

A control of the form `assert_eq!(gate(10), true)` stays `exposed`. A let-bound
owner call whose binding a later exact assertion observes (`let got = gate(10);
assert_eq!(got, true)`) also pairs. Pairing reuses activation's boundary `==`
facts, so a same-test exact oracle that already infected through a named
constant or helper hop stays paired. A same-test mix that calls the boundary
without asserting and asserts a far call (`let _ = gate(10); assert_eq!(gate(100),
true)`) does not pair.

A `return_value` probe whose changed expression is one bare returned
comparison (`x >= 10` replacing `x > 10` as the tail of a `-> bool` owner) is
that comparison's predicate and pairs the same way (#16114). An owner-return
pin (RIPR-SPEC-0197) is an admitted same-test oracle, not an exemption from
pairing: `assert_eq!(gate(100), true)` in one test and bare `gate(10)` and
`gate(9)` calls in another leave both `>` and `>=` passing, so the
`return_value` finding reads `weakly_exposed` with `same_test_pairing_missing`,
like the `predicate` finding beside it. The same holds when the boundary
input is asserted only on a sibling module's same-named owner. A test that
asserts both sides of the edge (`gate(10) == true`, `gate(9) == false`) keeps
`exposed`. A threshold move to a different literal (`x > 100` to `x > 102`)
also pairs through an admitted oracle whose own owner call passes a literal
that separates the old and new comparison (`assert!(!thr(101))`), since no
`==` boundary exists there; the literal and the asserted call are one text.
Otherwise a moved threshold pairs at its separating input, not at the new
threshold, for the returned comparison as for the predicate (#19799): after
`score >= 70` becomes `score >= 71`, `assert_eq!(ok(69), false)` and
`assert_eq!(ok(71), true)` hold on both lines, so the `return_value` finding
reads `weakly_exposed` beside its `predicate` twin.
A limit written on the left reads the same (#21954): `10 <= v` moved to
`11 <= v` asks for `v == 10`, not for `v == 11`, where both versions agree.
A test that names the owner exactly once, as `let got = gate(10);`, pairs
through that call when every later read of `got` sits on the lines of one
admitted owner pin (`assert_eq!(got, true)`, or a check helper's call
`check(got, true)?` whose helper never names the owner) and the binding is
never reassigned or lent `&mut`: the pin can observe only that call. Only a
`!=` counts as a comparison operator, so a macro tail such as
`write!(f, "{:{<3}F", self.0)` keeps its return-value reading.
Compound (`&&`/`||`) returns keep the RIPR-SPEC-0197 short-circuit reading.

A related test also pairs when it panics on the wrong boundary result
(#20216): `if !gate(10) { panic!("old") }` is that comparison's own check,
although RIPR-SPEC-0154 extracts no oracle from it. It counts only when all of
these hold, for the `return_value` finding and the `predicate` finding on the
same line:

- the comparison is the owner's one exit and its one changed line;
- the condition is one whole owner call, plain, negated, or compared with a
  boolean literal, whose literal input separates the old and new comparison;
- the `if` has no `else` and no attribute, and its body is exactly one
  `panic!`, `unreachable!`, `todo!` or `unimplemented!` that no item of the
  file shadows;
- the panic's arguments hold no bracketed group but the tested call's own;
- the guard passes the same execution admission as an owner pin
  (RIPR-SPEC-0197), and the call settles on the owner;
- the test names no process exit and no indexed function that reaches one,
  under its own name or one a `use`, `const` or `static` item gives it, and it
  invokes no macro but the standard expression macros. The owner counts too,
  and so does any indexed `drop`, `fmt` or `deref`, which runs unnamed. An exit
  inside a crate the index does not hold is not seen.

The discriminate summary then names the guarded call and its line instead of
the exact assertion beside it. A guard read any other way (a bound result, an
`else` arm, a body that does more than panic, a method owner, a file-local
helper) keeps `same_test_pairing_missing`, and so does a changed `Drop` or
`Not` body the call may run.

Pairing also retains the individual call's definition identity. A test that
discards `a::gate(10)`, asserts `a::gate(11)` and asserts `b::gate(10)` does
not establish a discriminator for `a::gate`. The same restriction applies
when the sibling result is let-bound or the test imports the sibling and
calls it by its bare name. Coarse test reach is not assertion-call identity.
Qualified calls reuse activation's owner resolver; bare calls with indexed
same-named rivals must resolve to the changed definition. Unsettled bindings
remain unconfirmed, including a function-local relative import the bounded
resolver cannot place (`use a::gate`). A crate-anchored import
(`use crate::a::gate`) and direct or let-bound owner-qualified calls retain
their existing credit. These restrictions do not replace helper or wrapper
pairing with a new owner-return-pin requirement.
The same identity rule applies to inline adaptor-element oracles, using the
compared operands rather than diagnostic formatting arguments. A let-bound
owner call keeps its identity when an unrelated sibling call follows its
initializer statement on the same physical line. Identity and activation read
the same balanced initializer span; later statements cannot lend it a boundary
call, and a block-internal semicolon does not truncate its identity check.
For a free-owner block initializer, both checks use its returned whole call through
plain nested block tails and parentheses. Discarded owner or sibling calls
cannot lend that result either identity or activation. Constant, far-input,
wrapper, conditional and alias tails do not establish an owner-boundary result.
Projected block tails do not borrow coarse line-level activation; unresolved
arguments stay unconfirmed. Labelled, deferred, early-exit or locally rebound
bare-call block forms remain outside this bounded proof. Inherent-owner binding
analysis retains its separate existing authority; this rule adds no receiver proof.

For an owner declared in an `impl` or `trait` block, activation reads a call of
the owner's name as an owner input only when every spelling of that name on
the call's line settles on the owner: a method call, or a type path whose last
segment is the owner's self type (anchored to the owner's module when another
type of that name has a same-named method) (#19638). A bare `check(10)` of the
test file's own `fn check`, `L::check(10)` on a test-file type, and a line that
also holds such a call (`C::check(50) && !check(10)`) supply no boundary input,
whether they sit in the test that runs the owner, another test or another test
file. A test with no such call reads as before. A type path the reader cannot
settle also supplies none, so it can only withhold: a renaming import of the
type, `<C as Tr>::check`, `Tr::check`, a leading `::demo::C::check`, a generic
`C::<u8>::check`, and `C::check(10)` for a trait-declared default owner. The reader does not
resolve imports, so a same-named type with a same-named method declared in a
test file also withholds a bare `C::check(10)` beside `use demo::C;`, while
the spelled `demo::C::check(10)` settles. Deferring that case to the
test-file type reader (#19619) was tried and dropped: outside that reader's
closed form (a `Result` test, a block-local `use`, a `cfg` module, a trait
impl, a helper call) the bare call runs the test-file type, so the deferral
read those `exposed`. #19619's own rows therefore check that its stand-downs
keep the test related (`exposed` or `weakly_exposed`). This
rule adds no receiver proof beyond the owner's own declaration: a method call
never settles on an owner without a `self` parameter. A method call whose
every spelling of the name names its receiver as another indexed type with its
own `self` method of that name (`L.check(10)` beside a test-file `impl L` or
`impl Tr for L`, or `demo::E.check(10)` for a second library impl) runs that
type's method and supplies no boundary input (#19647); a receiver the line does
not name (a binding, a call result) still settles by syntax. Free-function owners keep
their own bare and module-path identity rules above.

A binding does not lend its boundary either when the test builds it as another
type: an assertion whose every call of the owner's name runs another workspace
type's own inherent method (RIPR-SPEC-0197, #17875) pairs with nothing.
`let other = Other { m: 1 }; assert_eq!(other.over(10), false);` beside
`assert_eq!(limits.over(9), false);` leaves `Limits::over` unpaired (#22672).
A receiver the test writes as a value is typed through a borrow, a `Box::new`, a
module path and a unit struct's name. One whose type is not established keeps
the syntax reading.
Calls in one assertion or one binding are read the same way, each for its own
receiver: `assert_eq!((other.over(10), limits.over(50)), (false, true))` feeds
`Limits::over` only 50 and pairs with nothing, while
`(other.over(10), limits.over(10))` pairs (#22672).
Beside such a call, the owner's own input is also read through a one-parameter
closure (`let run = |x| limits.over(x);`, then `run(10)`). A local declared
without a value (`let got;`) is bound by the `got = limits.over(10);` that
follows in the same block.

A comparison operand that names a constant of the owner's own module or `impl`
is read as that constant's number, with a bounded offset: `x > Self::LIMIT` and
`x > LIMIT - 2` pair with the same calls as `x > 10` and `x > 8`, for methods
as for free functions (#22672). An argument that names the constant
(`limits.over(Limits::LIMIT)`) pairs when the asserted operand is that one
method call and nothing around it. Underscores in a number do not matter.

An owner-call argument is a boundary input only when it is the literal itself
(including a type suffix such as `10u32`), a named local bound to that literal,
or a form infection already recorded as `==` the boundary. An expression that
merely contains the literal does not pair, including `gate(if false { 10 } else
{ 50 })`, `gate(std::cmp::max(10, 50))`, and a bool-owner `assert!(gate(..))`
pin of either shape (#6668). Those cases fall back to `same_test_pairing_missing`.

A private helper reached only through a wrapper (RIPR-SPEC-0159 chain,
#6694 / #6672) pairs on the wrapper call: an admitted discriminating
assertion whose subject is one call of the chain's entry, that names no
second entry call and no owner call, and whose entry arguments are each a
plain identifier, a whole scalar literal or a path (a scalar buried in a
compound argument such as `entry(std::cmp::max(10, 50))` or `entry(10 * 2)`
does not pair, since activation binds its first scalar), pairs when activation recorded a
boundary `==` row bound down the chain from that assertion's line. This
holds only when every hop hands its call's result to its caller's return:
the caller body has no `return` or `?`, it does not rebind or assign a
parameter it forwards to the hop, and its tail is the hop call itself or
`if <call> { A } else { B }` (or `if !<call>`) where `A` and `B` are
literals of distinct values (`05` and `5` are equal; an escaped string or
char literal never counts as distinct). A discarded, let-bound, transformed, branch-guarded or
computed-branch result, or a rebound forwarded parameter, keeps the
pairing missing (and RIPR-SPEC-0159 makes propagation unknown). The helper's
own propagation (#6694) reads a helper whose whole body is the tail
`if <cond> {` / `a` / `} else {` / `b` / `}` over two distinct parameters of
the helper (`if cap < value { cap } else { value }`) as returning the first
branch's parameter: the condition decides the returned value, so the
predicate has a return sink. It needs the `if` to be the only statement (an
earlier `let` could rebind a parameter), a non-unit return, the probe to be
that condition, and distinct bare parameter names; a literal, call, repeated
or non-parameter branch keeps the adjacency reading and its abstention. A match
guard that only reads a forwarded parameter (`n if n > qty =>`) is not a
rebinding; a pattern that binds it (`Some(qty) =>`) is. The row must come
from the entry call on the assertion's own line, in the assertion's own
test: activation is recomputed from that test alone, because a row carries
no source test and another test in another file can share the line. That
line holds one entry call and no direct owner call. A computed hop argument
already stops the row transfer (RIPR-SPEC-0159), so no `==` row exists to
pair, and so does an entry call shadowed by a test-local closure or nested
fn of the entry's name. The owner-return pin (RIPR-SPEC-0197) judges the owner's own call and
never admits a wrapper assertion here.

The `return_value` twin of that private predicate may confirm the same wrapper
assertion when the owner-return shape is an unconditional whole `bool` tail
(RIPR-SPEC-0197's `Any` path), and the test reaches it only through the helper
chain (#9849). This separate confirmation requires an admitted bare `assert_eq!`
whose whole compared operand is the entry call and whose other operand is one
numeric or boolean literal. The same per-test boundary row and result-forwarding
chain are required. A projected or transformed operand, computed or named
expectation, short-circuit owner tail, and discarded or recomputed helper result
receive no new credit. Direct owner-return pin admission remains unchanged.

A `let`-bound boundary name stays paired only while the binding still holds
the call's result. A post-`let` reassignment (`got = true`), compound
assignment (`got += 1`), or `&mut` borrow (`&mut got`) voids the binding
fail-closed, so a later exact assertion on the name does not pair (#7004).
`let mut` alone does not void, and a mutation before the boundary `let`
does not void the fresh binding. Re-`let` shadowing is unchanged.

Two more writes void the binding (#20121). A destructuring assignment that
names it does: the left side is a parenthesised or bracketed pattern of plain
names and `_`, possibly nested (`(got, _) = (true, 0)`, `[got, _] = pair`). A
`let` is a binding and not an assignment, and a left side with a call, an
index, a field, a deref or a struct pattern is not read, since `table[got] =
1` only reads the name. On a `let mut` binding, a statement that starts with
`got.clone_from(..)` does too. Neither is read when its right side or argument
mentions the binding (`(got, n) = (got.clone(), 1)`,
`got.clone_from(&got.clone())`), since the value may be kept. Every other
method call is read past, because most keep the value or derive from it
(`got.sort()`, `got.pop()`, `got.validate()`) and without receiver resolution
a wider reading costs discriminating tests their pairing. Both forms are read
as the plain assignment is: by text, so a write to a same-named closure
parameter, a write in code that never runs, and a write of a value that itself
comes from the owner void the pairing as `got = ..` does. Another overwriting
method (`got.clear()`, a test type's `got.reset()`), a field or index write,
and a write that is not at the start of a statement or whose right side holds
a brace are known limits. As for the earlier forms, a write after the
assertion does not void it.
Fixtures: `fixtures/rust_predicate_owner_value_masked_clone_from` and
`fixtures/rust_predicate_owner_value_masked_tuple_assign`.

Bindings the `let name = ..` reader does not see (#20227). A `let` with a
pattern (`let (got, _n) = ..`), a `for` pattern, an `if let` or `while let`
pattern and a closure parameter bind a name again without a plain `let`.
While such a binding is in scope the boundary binding of the same name is
hidden: an assertion there pairs with no boundary call through that name.

The binding hides only when what it is given is literal data on the same
line: numbers, `true`/`false`, `Some`/`None`/`Ok`/`Err`, a struct literal
with its field labels and path, and nothing else (no call, method, macro,
range or other name). `let (got, _n) = (true, 1);`, `for got in [true] {` and
`let P { got } = P { got: true };` hide; `let (got, _n) = (over(10), 1);`,
`for got in [got] {` and `let (got, _n) = (LIMIT, 1);` may carry the boundary
result into the new binding and read as before. A closure parameter hides in
two forms: the closure is bound by a plain `let` and every other mention of
its name in the test is a call with literal-data arguments
(`let f = |got: bool| ..; f(true);`), or it is passed to a method of literal
data, whose method names are then allowed, with the statement on one line
(`[true].iter().for_each(|got| ..)`).

Scopes: a pattern `let` hides for the rest of its block; a `for`, `if let` or
`while let` inside its body, which is the first `{` outside the brackets
opened after the pattern; a closure parameter until the closure's body ends
(the first `,` or `;` outside its brackets, the `<` of a turbofish or of the
return type counted as one, or the bracket closing around it). A later plain
`let` of the name is the binding in force again for as long as its own block
lasts, and one that does not start its line returns the name to the earlier
reading. The names are the binding identifiers of the parsed pattern: a
field name (`P { got: y, .. }`), a path segment or a type is not one, and a
pattern that does not parse hides nothing. The reading only hides: nothing
it reads can pair an assertion that did not pair before. Known limits, read
as before: a pattern, parameter list or value that spans lines, a `match`
arm pattern, a nested function's parameters, a closure called in place or
passed to a function, and a binding made inside the assertion's own text.

Scope of a written binding (#20144). A write of any of these forms takes the
boundary mark off the binding it lands on, the deepest same-named one in
scope, and leaves that binding in scope: it keeps hiding an outer binding of
the same name, so an assertion on a written inner local does not pair with the
outer boundary call. A block ends at its closing brace, not at the end of the
brace's line, so an inner local is gone before code that shares the closing
line is read (`} else { got = true; }` writes the outer binding, and an
assertion in a block opened by `} {` observes the outer one), and a block's
last expression without a `;` is read inside it (`if c { got = 0 }`). The
assertion's own line is read up to the assertion: blocks closed before it are
closed, blocks closed after it are not (`assert_eq!(got, true); }` observes
inside the block), writes in the assertion's own operands on that line are
still read at the assertion's depth, as are those inside a block on the later
lines of a wrapped assertion up to its closing bracket (#20227; not when one
of those lines spells a `let`, `for`, `fn`, `match`, a closure, a macro call
or a field write, since the write may land on a binding made there), and code after the assertion on its line is
not read,
whatever the assertion's form (#17059 read past it for a direct boolean read
only). The assertion's place is settled when the first line of its text stands
on the line as code exactly once, or ends the line for an assertion that
continues below; when the text stands there more than once the assertion pairs
with no local, and when it is not found braces after the line's first code
character are not followed. A `let` that does not start its line is still not
registered, so a one-line block's inner local is a known limit, as is a name
bound by a pattern (`for got in ..`, a closure parameter), which is not tracked
and so does not hide an outer binding: `|got: bool| assert_eq!(got, true)`
beside a boundary local `got` pairs with it, also when a write of that local
and the closure's call follow on the same line. An assertion on an inner
boundary local after a value-preserving write (`got = got.clone();`) is not
paired, where it used to pair through an outer same-named boundary binding.

A name bound by the pattern of a `for` over a constant-row table (RIPR-SPEC-0197,
#5328) is also a boundary input, one value per row: `for (amount, want) in
[(99, 99), (100, 90)] { assert_eq!(gate(amount), want); }` pairs when some row
holds the boundary. The name's only binding in the test must be a plain
identifier that is the whole pattern of an unlabeled `for` or one field of a
flat tuple pattern whose fields are identifiers or `_`, every row must be a
tuple of that arity, and every cell of the column must be one whole numeric or
boolean literal (a string, char, constructor or call yields nothing);
otherwise the column yields nothing. A `break`, `continue` or `return`
anywhere in the loop body voids the column, since a row after it may never
reach the call; so does an `if`, `match`, `while`, `loop`, nested `for`,
`|` (a closure), `&&` or `||` anywhere in the body, since it can run the call
for some rows alone (`if let Some(want) = want { .. }`), and so does any macro
argument that names the column beside `|`, `let`, `for`, `fn` or `=>`, since
the parser cannot see a rebinding there.

The name may also stand for a part of the row (#23002): a field read from it
(`row.0`), a name in a nested tuple pattern, or a name that plain `let`
statements of the loop's own body take from the row (`let (amount, want) =
row;`, `let amount = *row_amount;`), through any number of such steps up to
eight. A name bound twice counts only when the later `let` holds the same part
as the loop's own binding (`let amount = *amount;`). A `..` in the pattern, a
`mut` or `ref` binding, `let .. else`, an attribute and any other initializer
yield nothing. A `for` whose last statement is `break;` or `return;` runs its
first row only. Under a last `if amount == 0 { break; }`, with an integer
literal and integer cells, the rows up to the first equal cell run. Any other
early exit still voids the column.

Cells of one row stay together: a call with two table-bound arguments is one
input row per table row, so `[(100, 99, ..), (99, 100, ..)]` never feeds
`amount == threshold`. A literal or `let`-bound argument holds for every row
and joins each one. Columns of one rstest `#[case(..)]` row stay correlated:
a call reads each readable case row once, and a case row with an unreadable
cell is dropped whole rather than zipped with another row's cells (#7127). A
case row and a constant-row table inside the test are independent dimensions,
because each case runs every table row, so the call contributes their product.
That product is bounded at 4096 rows for each argument row of a call
(`CASE_TABLE_ROW_BUDGET`, #18002). Past the budget the call contributes no
input rows, never a truncated or invented subset. Because the dropped rows may
hold the boundary input, the remaining calls' rows cannot name a missing
boundary test: when any related call to the owner (or to its helper chain's
entry) passes the budget, the boundary is unresolved, reads
`infection_unknown`, and its infection reason names the exhausted budget.
Rows that were read still count: when another call's read row sits on the
boundary, that observed equality credits the boundary first. A non-predicate
finding reached only through a helper chain whose entry call passes the
budget reads infection unknown for the same reason.

A plain `extern crate demo;` in the test file binds the crate `demo` names
anyway, so `demo::f(8)` pairs as it does without the item (#20440). A rename
(`extern crate other as demo;`) or an attribute such as `#[macro_use]` keeps
it a binding that ripr does not read through. Proof: `crates/ripr/tests/extern_crate_own_library.rs`.

An equality-boundary input credits a changed comparison only when the edit
changes the comparison's result at equality. `left == right` edited to
`left <= right` (or `<` to `!=`, `>=` to `==`, any two operators that both hold
or both fail when the operands are equal) differs only off equality, so an
input with `left == right` does not reach it (#18641). When both operands are
parameters or integer literals and the edit keeps them, the owner-call input
rows (literals, constant-row tables, rstest cases) decide it: a row on which
the old and new comparison differ keeps the credit, and otherwise infection
reads `infection_unknown`, naming both comparisons. A literal-input baseline
that shows every asserted call agrees still reads weak. Operands computed
from locals, a row ripr cannot read in full (a constant or call argument),
swapped operands (`right >= left`), method owners and path-qualified calls
(`mylib::same(1, 2)`) keep the existing reading; those shapes are not yet
decided by rows. Two limits lean conservative: rstest cases the row reader
drops (see above) are not counted, and a qualified call is not read as a row,
so a separating input written that way leaves the reading `infection_unknown`
rather than credited. Rows come only from direct calls of the owner, so a
separating input that reaches it through a wrapper function is not counted
either.

An equality-boundary input also credits nothing when both sides of the
comparison give the same result there (#21839). A clamp does:
`if min > 20 { return 20; } min` returns 20 for 20 with the guard, without it
and with `>=`. The boundary reads unresolved, no equality input is asked for,
and the repo seam grip withholds the same credit and the same request. The
`if` must have the comparison as its whole condition, and its two sides must
give values that read the same once one compared operand is written as the
other. A bare `n = top;` is the same clamp. A call, other than `Some`, `Ok` or
`Err` around such a value, keeps the reading, and so does any other shape.
An owner that spells the comparison anywhere else (`let over = min > 20;`)
keeps it too, because the changed line may be that one.

When the diff has the old comparison, the clamp's boundary is read past the
limit instead: at any other input for which the old and the new comparison
disagree. `min > 10` to `min > 20` is observed by a test at 15, and
`min < 20` to `min > 20` by a test at 25. With no such test input, two integer
literal limits name one to ask for, and a limit that is a parameter or a
constant leaves the reading unresolved. `min > 20` to `min >= 20` disagrees at
the limit alone, so it stays `infection_unknown`. An edit that only turns the
comparison round (`v < 10` to `v > 10`) or respells it (`v > cap` to
`cap < v`) keeps its reading when tests pass inputs past the limit on both
sides.

One diff can move the constant a comparison names and change the comparison
with it (`CAP` from 10 to 20 beside `n > CAP` to `n >= CAP`, #20541). The
source on hand holds only the new value, so reading both versions with it
misreads the old side. When the owner's file declares the constant on one line
that the diff changes to another integer, the old comparison is evaluated with
the old value and the new one with the new value, at every owner call of the
related tests. If every call is read as integers and none separates the two,
infection is unknown. When the two comparisons agree for every integer (`CAP`
from 10 to 11), the edit is an equivalent rewrite and keeps its reading
(#17309), as `n > 10` to `n >= 11` does. A call that separates them, a call that is not read
(also when one `#[case(..)]` row of its test is not), a
test that names the constant (it may feed the moved value to the owner), a test
that names the owner without calling it (`any(over)`, `let f = over;`), an owner
that uses the constant a second time (`n - CAP` in the branch), a
constant in another file, a second declaration of the name in the owner's file,
a constant declared in another module of the file or on another type than the
owner's `Self`, a `use` in the owner's body and a receiver field keep the reading they had. The
rule only withholds credit; the same edit written with number literals is a
separate reading and does not change.

When the two comparisons differ somewhere but not on every integer, a related
test row that separates them still earns `exposed` only when that row is read
and asserted in the same test: each version is evaluated with its own constant
value at the row's input (`CAP` from 10 to 12 beside `n > CAP` to `n >= CAP`;
`assert!(!over(11))` fails on the old source and passes on the new, while
`assert!(over(12))` alone passes on both and does not read `exposed`). Rows are
not merged across tests, ignored tests, or unread calls. Proof:
`crates/ripr/tests/moved_constant_boundary_20541.rs`,
`crates/ripr/tests/moved_constant_boundary_20914.rs`.

An assertion RIPR-SPEC-0197 rule 7 borrows from a test-local check helper
(#6482, including a top-level helper in a crate-root `tests/<name>.rs`
integration target relative to the owning manifest whose body has
`assert_eq!`, #7125; not a `src/tests/` module, nested `tests/support/`
file, a nested package the workspace `[workspace] exclude`s, a
`harness = false` target, a `test = false` target, or a `tests/*.rs`
helper that only uses `assert!` or `.contains()`)
names the helper's
parameters, not the test's inputs:

```rust
fn check_pass(score: u32, want: bool) { assert_eq!(passes(score), want); }
#[test] fn pass_mark() { check_pass(50, true); check_pass(49, false); }
```

It pairs when activation's `==` fact sits on the line of one of the test's
calls to that helper, and every link from that call to the compared value is
fixed:

- the call is one the admission found on the test's eager path, and it is
  the only call expression on its line, so the fact describes that call;
- the helper's parameters are plain identifier patterns its body never
  rebinds (no `mut`, `ref`, sub-pattern, or same-named `let`, closure
  parameter or nested item);
- the helper calls the owner exactly once, and that call is a whole compared
  operand whose arguments are the helper's parameters passed unchanged
  (`passes(score)`, not `passes(score + 1)` or `{ let score = 1;
  passes(score) }`);
- the call passes only scalar literals (`check_pass(50, true)`, not
  `check_pass(n, true)`), with no comment or string before it on its line,
  and the activation fact's `parameter == value` equals the literal this call
  feeds that owner parameter through the helper's parameter slot.
  Activation's facts are pooled across related tests without file identity,
  so a fact from another file's same-line call through a different helper
  cannot stand in for this call's input.

A borrowed assertion pairs only this way: its operands name the helper's
parameters, so the direct owner-call and bound-name paths, which read the
test's own bindings, never see it. The same holds for any assertion outside
the test's own lines, including a harness-registry callback's assertions
credited to a trial: they no longer pair through the test's bindings, which
can only withhold pairing.

The same owner-name defeats as an inline oracle apply. Anything else keeps
`same_test_pairing_missing`.

Other helper-call transfer, proximity-only oracle credit, and bare-name method
relation are out of scope.

A per-byte slice-counter boundary (a loop counter that grows once per element
of a literal slice argument, #5346) pairs each literal call row only through
that call's own `assert_eq!` (#14372). The expected operand must not mention
the owner, and a mentioned `Ok` or `Err` must be the prelude's (neither the
test's file nor the owner's file declares, imports, renames to or
glob-imports another). A row whose counter reaches the predicate must expect
exactly the value the guard returns; any other row must expect neither that
value nor an `Err(..)`. A row that fails earlier, for example on a bad
element behind `?`, never reaches the boundary, so both versions return the
same value for it. The expected value names only constants (capitalised
types and variants, paths such as `u64::MAX`, literals), never a local, a
call or a free `SCREAMING` constant. The flipping pair of adjacent lengths
must also share elements: the longer row starts with the shorter row's
elements, so it runs the same iterations and reaches the boundary on the
next one. A row read any other way is dropped, which can only withhold the
boundary credit.

## Required Evidence

- A fixture matching the reproduction reads below `exposed`, with
  `same_test_pairing_missing` in the discriminate summary.
- A control where one test does both (`assert_eq!(gate(10), true)`, and
  `fixtures/strong_boundary_oracle`) stays `exposed`.
- Unit tests cover a borrowed check-helper assertion pairing through its
  call, with a control that the same assertion without the loan does not,
  and refusals for a fact on another line, a call outside the admission's
  eager lone-line calls, unmappable parameters, a second owner call in the
  helper, a computed, partial or block operand, another function's call
  on the line, and a helper call passing a local or computed input, which
  another test's identical same-line call could bind differently in the
  pooled activation facts (#6482).
- Unit tests cover split tests, same-call pairing, same-test split calls,
  same-line split calls, unused-argument literals, shadowed bindings,
  let-bound pairing including short names, buried-literal if-expression and
  `std::cmp::max` arguments (including `assert!`), typed literals, locals
  bound to the boundary, named-constant pairing through infection `==`,
  named-constant pairing when an unrelated extra argument is compound,
  post-`let` reassignment, compound assignment, and `&mut` borrows (each
  voiding the binding), and the unmutated `let mut` control that still pairs.
- Golden drift is reviewed row by row: every downgrade names the missing
  same-test pairing, and no finding gains a class.
- An honesty-corpus case independently prohibits `exposed` on the split
  reproduction, and one case per post-`let` mutation variant
  (reassignment, compound assignment, mutable borrow) does the same.

## Non-Goals

- No helper-call assertion credit beyond rule 7's borrowed assertions
  (#4574, #4715, #6482).
- No change to proximity-only oracle credit (#4486).
- No change to bare-name method relation (#4760).
- No runtime mutation vocabulary.
- No schema bump.

## Acceptance Examples

1. Given `boundary` calling `gate(10)` with no oracle and `far` asserting
   `gate(100) == true`, when the predicate `input >= 10` is classified, then
   the finding is at most `weakly_exposed` and names `same_test_pairing_missing`.
2. Given `assert_eq!(gate(10), true)` in one test, when the same predicate is
   classified, then the finding stays `exposed`. The `strong_boundary_oracle`
   fixture remains `exposed`.
3. Given `let _ = gate(10); assert_eq!(gate(100), true)` in one test, when the
   predicate is classified, then it does not pair.
4. Given `assert_eq!(gate(if false { 10 } else { 50 }), true)` or
   `assert_eq!(gate(std::cmp::max(10, 50)), true)`, when the predicate is
   classified, then it does not pair: the evaluated argument is 50.
5. Given `let threshold = 10; assert_eq!(gate(threshold), true)`, or
   `assert_eq!(gate(10u32), true)`, or `assert_eq!(gate(LIMIT), true)` with an
   infection `==` fact, when the predicate is classified, then it pairs.
   `assert_eq!(gate(LIMIT, make_context()), true)` with that same `==` fact
   also pairs: the extra compound argument is not the compared parameter.
   `assert_eq!(bulk_rate(parcels::BULK_ITEMS), 90)` with `items == BULK_ITEMS`
   also pairs: a path-qualified constant is still the named boundary.
   Given `let amount = raw; amount >= threshold` and
   `assert_eq!(gate(if false { 10 } else { 50 }, 10), true)`, pairing does
   not treat the aliased input as a boundary just because `threshold` is 10.
6. Given private `fn is_bulk(qty: u32) -> bool { 10 <= qty }` reached only
   through `pub fn order_discount(qty: u32) -> u32 { if is_bulk(qty) { 5 } else
   { 0 } }` and `assert_eq!(order_discount(10), 5)`, when the predicate is
   classified, then it pairs. With `let _ = is_bulk(qty); 5` as the wrapper
   body, or with the tests calling only `order_discount(12)` and
   `order_discount(3)`, it does not.
7. Given `let mut got = gate(10); got = true; assert_eq!(got, true)`, or
   `got += 1` / `&mut got` in place of the reassignment, when the predicate
   is classified, then it does not pair: the binding no longer holds the
   boundary call's result. Given `got` then `= true;` on the next line, it
   also does not pair (#7042 item 4). A `let` that exists only inside a
   string or comment does not replace a real binding. Given
   `let mut got = gate(10);` with no later mutation, then
   `assert_eq!(got, true)` still pairs, including when the assertion is
   wrapped across lines or the boundary argument is a quoted literal.

## Test Mapping

- `crates/ripr/tests/owner_pin_execution/boundary_call_identity.rs`
- `crates/ripr/tests/rival_name_boundary_input.rs` (#19638)
- `crates/ripr/tests/trait_owner_rival_receiver.rs` (#19647)
- `crates/ripr/tests/method_constant_boundary.rs` (#22672)
- `fixtures/boundary_pairing_sibling_owner`
- `fixtures/boundary_pairing_sibling_element`
- `crates/ripr/src/analysis/classify/boundary_pairing.rs`
- `crates/ripr/src/analysis/classify/owner_pin/tests/helper_pins.rs::the_loan_maps_only_plain_parameters_and_lone_eager_calls`
- `fixtures/split_test_boundary_oracle` (the `return_value` probe too, #16114)
- `fixtures/returned_comparison_same_test_boundary_pin`
- `fixtures/returned_comparison_panic_guard`
- `fixtures/returned_comparison_panic_guard_control`
- `fixtures/rust_moved_threshold_returned_comparison_at_new_bound` (#19799)
- `fixtures/rust_moved_threshold_returned_comparison_separating_control` (#19799)
- `crates/ripr/tests/returned_comparison_boundary.rs`
- `crates/ripr/tests/check_helper_argument_pins.rs`
- `fixtures/predicate_boundary_oracle_refused`
- `fixtures/predicate_boundary_oracle_admitted`
- `fixtures/predicate_pairing_reassigned_binding`
- `fixtures/predicate_pairing_compound_assigned_binding`
- `fixtures/predicate_pairing_mutably_borrowed_binding`
- `fixtures/predicate_pairing_newline_split_reassigned_binding`
- `crates/ripr/tests/owner_pin_execution.rs::predicate_pairing_cannot_reuse_refused_boundary_equalities`
- `crates/ripr/tests/helper_wrapper_reach.rs` (including `parameter_returning_helper_is_exposed_only_through_an_exact_forwarding_wrapper`)
- `crates/ripr/src/analysis/classify/flow/tests.rs::parameter_returning_tail_if_sinks_the_condition_only_when_whole_and_distinct`
- `fixtures/rust_wrapper_boolean_return_discarded`
- `fixtures/rust_wrapper_user_macro_guard`
- `fixtures/rust_wrapper_closure_shadowed_callee`
- `fixtures/rust_wrapper_crate_alias_logging_macro`
- `fixtures/rust_wrapper_unicode_macro_suffix`
- `fixtures/rust_wrapper_macro_bang_bidi_whitespace`

## Implementation Mapping

- `crates/ripr/src/analysis/classify/call_identity.rs`: shared definition
  identity used by direct and let-bound boundary-call pairing.
- `crates/ripr/src/analysis/classify/activation.rs`:
  `settled_owner_call_views`, the per-call owner identity activation reads
  for `impl` and `trait` owners (#19638), with the rival-receiver check
  `related_tests::method_calls_name_a_rival_receiver` (#19647).
- `crates/ripr/src/analysis/classify/boundary_pairing.rs`: pairing authority,
  including `loan_pairs_boundary_call` for borrowed check-helper assertions.
- `crates/ripr/src/analysis/classify/helper_transfer.rs`: the hop forwarding
  and parameter-rebinding checks the wrapper-entry pairing uses.
- `crates/ripr/src/analysis/syntax/owner_pin.rs`: the `HelperLoan` facts
  (helper, plain parameters, eager lone-line call lines) pairing reads.
- `crates/ripr/src/analysis/classify/reveal.rs`: the assertion-local
  `wrapper_return_pin` admission for the whole-return twin.
- `crates/ripr/src/analysis/classify/owner_pin.rs`:
  `is_unconditional_boolean_tail`, the owner shape the wrapper pin admits.
- `crates/ripr/src/analysis/classifier/evidence.rs`: apply the pairing gate
  before `exposed`.
- `crates/ripr/src/analysis/classify/decision.rs`: missing evidence names the
  split.

## Metrics

- `same_test_boundary_oracle_pairing`: a predicate does not read `exposed`
  unless one test both feeds a boundary input to the owner and holds a
  discriminating oracle on that call's result.
