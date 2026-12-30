# RIPR-SPEC-0228: Rust field writes are probed and observed, not unknown

Status: proposed

Owner: product / analysis

Created: 2026-10-04

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- None yet

Linked PRs:

- None yet

Support-tier impact:

- No tier change. A changed Rust field assignment (`recv.field = expr`,
  `recv.field op= expr`) gets a typed probe instead of `static_unknown`, and a
  test that calls the mutating owner and then reads that field exactly can
  confirm it. Python and TypeScript previews already probe field assignments
  (RIPR-SPEC-0027, RIPR-SPEC-0028); this closes the Rust asymmetry. Claim
  boundaries remain governed by [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No schema version bump. Two proposed `static_limit_kind` values are
  additive and would be documented in `docs/STATIC_LIMITS.md` and
  `docs/OUTPUT_SCHEMA.md` by the implementing PR.

## Problem

State changes through `&mut self` are a core Rust shape:

```rust
impl Counter {
    pub fn bump(&mut self) { self.count += 1; }   // changed from `+= 2`
}

#[test]
fn bumps() {
    let mut c = Counter::default();
    c.bump();
    assert_eq!(c.count, 1);
}
```

The parser emits no shape for assignments or compound assignments: a binary
expression counts only for predicate operators (`analysis/syntax/ra.rs`). The
lexical fallback needs a `:` without `::` to call a line a field
(`analysis/probes/lexical.rs`, `has_field_shape`). It masks strings and
comments on the changed line's own text first; masking is per line, so a
line inside a multi-line string or block comment, or one that starts
inside a string, is still read as code (#8013). So the line becomes a
`static_unknown` probe and the finding reads `static_unknown` with stop
reason `static_probe_unknown` and no `static_limit_kind`
(`analysis/classify/decision.rs`).

Measured on origin/main with `ripr check --diff`, a direct field assertion, a
getter assertion and a test that reads nothing all produce the same
`static_unknown`. ripr cannot tell an observed write from an unobserved one.
`self.state = State::Done` and `*p = v` fall the same way. The "Fill
spec-defined corpus cases" ledger crate reproduces it: `self.balance +=
amount` abstains although an `assert_eq!` catches every mutant.

Neighbouring shapes are already typed: `self.label = compute(x)` reads as a
`call_deletion`, and `self.items.push(x)` reads as `side_effect` with sink
`state_write`. RIPR-SPEC-0094's direct collection observer covers a bare
receiver (`items.push`) and leaves field-path receivers on its Part C.
RIPR-SPEC-0001 says labels "should be available for state writes" without
defining them for assignments.

A bare local accumulator update follows the call-free rule even when its
right-hand side calls something. `count += line.split_whitespace().count();`
and `count = count + f(x);` consume the call's value (#6677), so deleting the
call is not a mutant of the line; the lexical fallback no longer reads them as
`call_deletion` and the line reads `static_unknown`, like `sum += w;`
(`analysis/probes/lexical.rs`, `is_local_accumulator_assignment`; corpus row
`grid-loop-table`). Only a line holding one statement qualifies
(`count += 1; notify(x);` keeps its `call_deletion`). Diff pairing treats a
removed `call_deletion` line rewritten as such an update (`total =
compute(x);` to `total += compute(x);`) as the same edit when the update
consumes the removed line's outermost call, receiver included, or when the
removed call appends to the same accumulator (`push_str`, `push`, `extend`,
`extend_from_slice`, `append`) and the update adds the same argument calls
(`out.push_str(&format!(..));` to `out += &format!(..);`). The removed line
then mints no base-side `call_deletion` (`analysis/probes/diff.rs`,
`has_matching_added_line`). A different outer callee (`notify(total);` or
`notify(compute(x));` to `total += compute(x);`) or receiver (`a.f(x)` to
`b.f(x)`) is a real deletion of the removed call and keeps its
`call_deletion`. Closing braces after the one statement (`total += f(x); }`)
do not count as a second statement. Field, deref and index targets
(`self.total += f(x)`, `*out += f(x)`, `v[i] += f(x)`) and a
non-self-referential `total = compute(x)` keep their current families; the
latter also consumes the call's value, but this rule covers only updates that
accumulate into their target and leaves plain assignments to the existing
`call_deletion` handling. Crediting an accumulator observed
through an exact owner-return assertion needs loop-count reasoning
RIPR-SPEC-0197 leaves out, and stays future work.

## Behavior

### Probe

A changed Rust statement `place = expr` or `place op= expr`, where `place` is a
field path (`self.f`, `recv.f`, `recv.a.b`), produces a `field_construction`
probe whose field identity is the full projection path after the receiver
(`count` for `self.count`, `child.count` for `self.child.count`) and whose
expression is the assignment's right-hand side and operator. Every rule below
matches that full path: a read of `r.count` never observes a write to
`r.child.count`. It does not produce a
`static_unknown` probe for the same span.

### Observation

The probe is confirmed by a related test that:

In this section `f` is the full projection path (`r.child.count`, never
`r.count`, for a write to `self.child.count`).

1. calls the owner method on a local binding `r` (the receiver), and the
   changed statement is not inside a loop or closure, and after it, on any
   path to the owner's return, the body uses `self` only in plain reads of
   fields whose values are copied, or compared with a built-in operator on
   a primitive type (`let n = self.limit;`, `self.count > 3`). A comparison
   that dispatches to a workspace `PartialEq` or `PartialOrd` impl counts as
   a call, because that impl could write interior-mutable state. Any other later use refuses credit, written or
   implicit: an assignment to `f` or a prefix (`self.child = ..`,
   `*self = ..`), a method call on `self` or on any field path
   (`self.reset()`, `self.child.reset()`, `self.count.set(0)` through a
   `Cell`), `self` or a field passed to a call (`zero(self)`,
   `mem::take(&mut self.child)`), a closure capturing `self`, a macro call,
   or a use of any binding that borrows `self` or one of its fields
   (`let p = &mut self.count;` before or after the change). So
   `self.count += 1; self.count = 0` and `self.count += 2; self.reset()`
   both give no credit, and
2. after that call, holds an admitted exact oracle that reads `r.f`
   (`assert_eq!(r.f, v)`, or a whole-value comparison of `r` that names `f`
   under RIPR-SPEC-0225); and
3. between the owner call and that read, nothing else can write `r.f`: no
   method call on `r` taking `&mut self`, no assignment to `r` or `r.f`, no
   `&mut r` passed to a call, and no method call on `r` at all when `f` is a
   `Cell`, `RefCell`, `Mutex`, `RwLock` or atomic (interior mutability).
   Otherwise the read does not confirm
   (`c.bump(); c.reset(); assert_eq!(c.count, 0)` hides the mutant).

A field-collection comparison whose two sides read the same field path from
two bindings that each ran the owner before the read
(`c.add(20); d.add(20); assert_eq!(c.items, d.items)`) confirms nothing: a wrong
owner moves both sides together (#7135). The refusal needs equivalent
histories: each binding has the same constructor and the same ordered
statements using it (arguments included, binding name abstracted; read-only
uses of the collection are not history, whether spelled as the field or as the
read's getter: `d.history().len()`). Block conditions are not part of the history: two conditions cannot be shown
to diverge from their text (`if ready` against `if ready == true`), so twins
that match except for their guards stay refused. The history window ends at the `assert` on the read
line, so a rewrite on the same line before it counts. A different argument
(`c.add(2); d.add(4)`), call count or seeding (`d.items.push(20)`)
leaves the credit alone, because the sides diverge when the owner changes. A
constructor that cannot be found or that names the other binding
(`let d = c.clone()`) counts as equivalent; its statement is compared up to the
first brace, so a struct literal is matched on its head, not its fields. A twin
that never ran the owner (built or seeded independently) leaves the other side's
credit alone, except a twin built through the owner in its own `let`
(`let d = Bag::new().add(20).clone()`): that side's history is not
recoverable, so the comparison refuses. Only the declaration live at the read counts, so a later `let` of the same
name is not evidence. Histories compare source text, so equivalent spellings
of an argument (`10 + 10` against `20`) read as different and keep the
credit; chained sides refuse whatever their arguments. The owner call is
found as a
`binding.owner(..)` statement by method name only, so a twin cannot be shown
fed when it is built any other way. For whole-field equality, an inline helper result or a local
initialized from the result’s field must also be independent of the owner.
Each owner-fed side's history starts at its last unconditional full rewrite of
the compared field (#19220): `b.items.clear()`, `b.items = rhs`, `b = rhs` or
`*b = rhs`, at the declaring block's brace depth, so a rewrite inside an `if`, loop
or closure (or any nested block, even one that always runs) does not count, and
a rewrite that reads the binding or another compared binding does not either.
A `b.items = rhs` rewrite stays in the restarted history as its own text, so it
restarts a match only against a side that writes the same text. An owner
reassignment `b = rhs` (or `*b = rhs`) instead restarts the history as a new
declaration `let b = rhs`, so it matches a side declared with the same `rhs`
that was never reassigned;
`truncate`, `mem::take`, aliases and rebinding `let` are not read as rewrites.
A `clear()` or `b.items = rhs` erases only back to the
declaration, and only when every statement it erases touched nothing but that
field: a `b.items…` statement, or a bare owner call that is the whole
statement (no chained call after it) and whose every workspace body names no
`self` state but `self.items` (returning `self` for chaining is allowed). An
owner that also sets a counter or scale, another method, or an owner whose body
cannot be read keeps the full history. A `clear()` also needs the declaration
to be a no-argument `Type::new()` / `Type::default()` whose every workspace body
is a single struct literal setting the field to an empty std sequence
(`Vec::new()`, `Vec::default()`, `vec![]`, `VecDeque::new()`,
`VecDeque::default()`), closing at the body's end with the field at its top
level; a seeded,
delegating or derived constructor, or one that pushes after building the
value, is not proof. Interior mutability and statics stay outside this reading,
as for the rest of the twin rule. `b = rhs` replaces the whole owner
and with it the declaration. A twin that clears and runs
the owner again then matches one that only ran it, and the credit is withheld;
histories that still differ after the rewrite keep it. The pair is refused
when either the full histories or the restarted ones match, so a rewrite
honoured on one side only (the other guarded by an `if`) never turns a refused
pair into a credited one: the restart only withholds.
Both operand orders use the same rule (#18413). A helper result
wrapped in a struct-literal field initialiser (`Bag { items: make_bag(20).items }.items`)
or a wrapper call (`Ok::<_, ()>(make_bag(20)).unwrap().items`) is the same
operand, and a whole receiver compared as one value (`assert_eq!(c, Bag { .. })`)
is judged the same way; the whole-object effect observer applies this rule
too, so it cannot credit what the field read refuses. A turbofish generic
list is one argument group, so its comma does not split the operands (#19097).
Operands wrapped alike on both sides are judged as the unwrapped operands
(#19582): `format!("{:?}", X)` against `format!("{:?}", Y)`, the same with
`{:#?}` or `{}`, `X.as_slice()` against `Y.as_slice()`, and the lossy
readers `X.len()`, `X[N]` with the same integer literal `N`, and
`X.iter().collect::<Vec<_>>()` (#19658). The same pure reader of equal or
co-moving values keeps them so, which is enough for a refusal, and the forms
may nest eight deep. When the owner-fed side is a count read (`.len()` or
`.is_empty()`), the same refusal applies if the other side reaches the owner
through a helper inside a block, `if` or `match`
(`assert_eq!(c.items.len(), { make_bag(20).items.len() })`,
`assert_eq!(c.items.len(), (if true { make_bag(20).items.len() } else { 0 }))`,
#19093). A side that is a local the test binds once with a
plain `let NAME = ..;` (no `mut`, no pattern, no shadowing) is read as its
initializer, so `let exp = format!("{:?}", make_bag(20).items);` then
`assert_eq!(format!("{:?}", c.items), exp)` is judged like the inline form
(#19658). Only a refusal is added, wherever the assertion sits in the test:
a later assertion does not lift it, and the wrapped operands do not read as a
rewrite of the binding for a later pin, because a later argument of a
formatting or assertion macro (`format!("{:?}", c.items)`), `.as_slice()` and
a literal index (`c.items[0]`) are reads in rule 3's window (#19658). A
wrapped comparison a same-file test helper holds (`check(&c)` with
`fn check(b: &Bag) { assert_eq!(format!("{:?}", b.items), ..) }`) names the
helper's parameter, which no owner call in the test binds, so it is refused
unless the other side holds only literals (`vec![21]`, numbers, strings)
(#19658). An expected side that is another parameter of that helper
(`fn check(b: &Bag, want: &[u32])`) counts as literals when every free call of
the helper in the test passes a literal-only argument at that position with
the same argument count (`check(&c, &[21])`); a non-literal argument, a
rebinding of the parameter in the helper, or a second body under the helper's
name keeps the refusal (#20007). `X.contains(ARGS)` with the same argument
text on both sides is one more lossy reader, and
`format!("{got:?}")` prints the local `got` as `format!("{:?}", got)` does,
with that local then read as its initializer (#20422). The operands are judged
with the local as written too, so reading its initializer can only add a
refusal; a local bound to a call through a module path stays a local, and one
operand that is a saved `format!` string is read the same way. A view that hands out
the whole collection (`X.to_vec()`, `X[..]`, `X.as_slice()`,
`X.iter().collect::<Vec<_>>()`) comes off either side on its own, so
`&c.items[..]` against `make_bag(20).items` is judged as the plain comparison;
against a side of literals alone the view stays and its own reading applies
(#20422). Any other
wrapper on one side only, a different or unreadable format, an operand calling a function through
a module path (`other::make_bag(20)`, which may not be the helper that runs
the owner), and every other wrapper (`.first()`, a variable index) keep the plain
verdict, so a literal such as `format!("{:?}", c.items)` against `"[20]"` is
still credited. The whole-object effect observer credits no comparison whose
operands the owner cannot have written (#20020): literals, struct literals of
literals, `vec!`/`format!` around them, an empty std constructor
(`String::new()`), and field reads of a local the test binds once with a plain
`let NAME = ..;` to such a value and names nowhere else, so `let other = Bag
{ items: vec![20] };` then `assert_eq!(format!("{:?}", other.items),
format!("{:?}", vec![20]))` stays below `exposed`. A call, a method, a path, a
constant, `self`, a struct-update spread, an inline format capture, an
annotated or `mut` binding, and a local the test also names elsewhere (a move
`let d = c;`) keep the plain verdict. The same comparison inside the one
same-file test helper the test calls is read the same way (#20024): the
helper's parameters resolve at their call sites, so a parameter every call
binds to an owner-independent argument (a literal, or a fresh local like
`other`) reads as that value, and a parameter the helper names outside the
assertion, a helper with a second body, or a call of a different arity
keeps the plain verdict. Fail closed (#18003): when one compared
side is owner-fed and the other side is a binding that is not, the comparison
refuses and the credit is withheld unless ripr can show that other side
independent of the owner. The binding is judged by its live `let` and by any
later plain reassignment (`d = make_bag(20)`) of that same binding. A
definition at another block depth (an inner-block shadow, a write inside an
`if` or a loop) leaves the live value unresolved, so the comparison refuses.
An alias reads the value visible at its initializer. Parentheses preserve the
enclosed value.
A whole-object assertion that holds a block, `if`, `match` or other
control-flow expression (`assert_eq!(c.items, { make_bag(20).items })`) cannot
confirm the write: ripr does not follow the value a block builds (#18413
follow-up). The check is syntactic over the whole equality assertion, so a
braced closure body, a block in a message argument, a generic struct literal or
a control-flow keyword (`if`, `match`, `const`, `move`, a loop) also refuses;
that over-narrowing never credits. Mock and snapshot observers are not
equalities and keep their own route.
The binding is independent only when
its right-hand side is a plain numeric literal (`20`, `1_000u64`; not a range
`0..n`), a struct or array literal, `vec![..]` or a call whose callee
is resolvable and owner-free: every same-named same-crate body (a same-file
fixture helper `expected()`, `Bag::with_items(vec![21])`) contains no call or
bare path (a function pointer such as `Bag::add`) naming the owner and calls
only owner-free callees (two levels deep; beyond that it is unresolved). A
callee with no body in the crate (an import alias `use pa::make_bag as mb`, an
external or trait-provided function) is unresolved, except an explicit std
allow-list (`new`, `default`, `from`, `with_capacity`, `from_iter`, `Some`,
`Ok`, `Err`, `to_string`, `to_owned`, `into`, `to_vec`, `clone`, `expect`,
`unwrap_or`, `parse` and common collection mutators); a call through a local
closure is unresolved too, also when it receives a `&mut` borrow of the twin.
A std method that dispatches to a crate trait impl under another name
(`collect` runs `from_iter`, `into` runs `from`, `parse` runs `from_str`) is
owner-free only when every same-crate body of that name is. An operator that
touches the twin, in the test or in a helper body (`d += 20`,
`Bag::new() << 20`), is judged by every same-crate body of its operator-trait
method (`add_assign`, `shl`, ...). A macro other than a std macro (`vec!`,
`format!`, `assert*!`, ...) in the right-hand side, in a statement that touches
the twin or in a helper body hides its expansion and refuses. A right-hand side
holding a closure or a value read from a string literal (`"20".parse()`)
refuses too (an over-narrowing that never credits). Every argument
and receiver binding and every alias (`let e = d;`) must itself be
independent, transitively, and not owner-fed. A call written inline in an
argument of a statement that touches the twin (`d.items.extend(make_bag(20).items)`,
`d.items.push(items_of(20)[0])`, also through a local such as `make_bag(n)`) is
judged like a let-bound value: its callee must be resolvable and owner-free,
otherwise the twin is dependent and the credit is withheld (#19377). A
parenthesized callee (`(make_bag)(20)`, `((make_bag))(20)`) is the same call
(#19677); a name inside a call's argument list (`apply(make_bag)(20)`) is not
its callee. A
CamelCase name with no crate body (`EmbSku(..)`, `Some(..)`) is read as a
tuple-struct or variant constructor whose arguments are judged in turn; a local
closure or an all-caps name (a static fn pointer) is not. Known limits: an
import renamed to a CamelCase name (`use make_bag as Make`) passes as a
constructor, and an owner-free std free function outside the recognized std
names (`drop`, `std::mem::take`) withholds. Any later statement that mentions the twin together with an owner-fed binding
(`std::mem::swap(&mut d, &mut c)`, `mem::replace`, `d.items.extend(c.items..)`,
`d.items = c.items.clone()`) or with the owner's name makes it dependent, and
a struct update `Bag { ..c.clone() }` or field `items: c` is a use of `c` (only
a single `.` or `::` path or field step is skipped). A pattern `let` that binds it
(`let (d, _k) = ..`), a declaration without a value, a block, `if`/`match`, a
closure or a `&mut` borrow handed to a call that reaches the owner (or to no
call) refuses. A later shadowing `let` replaces an earlier owner-fed one, so
`let d = Bag::with_items(..)` after an owner-fed `d` is judged by the new
declaration. A call resolves by its path qualifier: a std-type path (`Vec::new()`,
`String::from`, `Box::new`) is the std function and never a same-named crate body,
a crate-type path (`Bag::new()`) resolves to that type's associated function, and
a call already being judged adds nothing; a method call resolves by name, and a
method called in a statement that touches the twin must itself never reach the
owner. The owner is matched by method name, not by type: a same-named
method of another type (`Other::add`) is a call of the owner's name inside a
helper, so a helper that calls it refuses, and a binding of that type driven by
`d.add(..)` is owner-fed by name (a pre-existing name-based limit; the class is
pinned weak, never exposed). Argument values are compared as text: a
variable argument (`d.add(n)`) or a looped driving statement keeps the
pre-existing textual-history limits of #7135 and is not claimed to fail
closed. A parameter or loop binding with no `let` in the test is not judged.

A read of a sibling field keeps a `FieldValue` missing discriminator for `f`,
as for constructed fields (RIPR-SPEC-0005). A test that reaches the owner and
reads nothing after the call follows the constructed-field classes: no oracle
on the receiver reads `reachable_unrevealed`, a weak or sibling read reads
`weakly_exposed`. An enum-variant write (`self.state = State::Done`) applies
RIPR-SPEC-0094 Part B variant scoping to the read.

Collection writes on a field path (`self.items.push(x)`,
`self.map.insert(k, v)`) extend the direct-collection observer (#4575, today
limited to `push` on a bare identifier in
`analysis/classify/propagation_witness.rs`) to field-path receivers and to
`insert`, so `c.items` in the test is the observed subject for `self.items`
in the owner. This is new behavior, not reuse. The getter rule under Limits applies to
these reads too (Decision 2): `c.history()` observes `self.log` only when
`history` resolves to a body returning `self.log`, and a shared name alone
never confirms a field-path collection write (examples 12 and 13).

A count-only read of a written map (`c.stock.len()`,
`c.stock.is_empty()`) does not confirm a deleted `insert` when the
test may already hold the inserted key (#8204): overwriting a
pre-existing key leaves the count unchanged, so
`shelf.stock.insert("A", 1); shelf.restock("A", 2);
assert_eq!(shelf.stock.len(), 1)` stays `weakly_exposed`, pinned by
`fixtures/rust_map_overwrite_count` in the RIPR-SPEC-0108 honesty
corpus. The same count from an empty start still confirms, as
`fixtures/rust_map_insert_count_empty` pins. A `push` count is
unaffected: appending changes the count whether or not the
collection started empty.

A read of only element zero of the written collection (`c.items.first()`,
`c.items.get(0)`, `c.items[0]`, typed or underscore spellings such as
`get(0usize)` and `[0_usize]`, first-element ranges such as `[..1]` and
`get(0..=0)`, and the bare-receiver and through-getter forms) does not
confirm a `push` (#8203): `push` appends, so element zero is the pushed
element only when the collection started empty. Such a test stays
`weakly_exposed`, pinned by `fixtures/rust_preseeded_first_element` in
the RIPR-SPEC-0108 honesty corpus. A read of the pushed element
(`last()`, a non-zero index, or the whole collection) still confirms,
as `fixtures/rust_pushed_element_last` pins. The one exception is a
bare receiver whose test body proves an empty start (a narrow empty
construction such as `Vec::new()` as the whole right-hand side, with
no test-side seeding of that receiver and at most one mutable escape,
counting `&mut *receiver`): there element zero is the pushed element,
and the read still confirms. Field-path first-element reads stay
demoted, because this observer does not establish the field
collection's start state. An `insert` write is not an append and keeps
its prior first-element credit; the read is not position-aware.

### Limits

- A read through a method (`r.count()`) confirms only when the method
  resolves to an inherent method of the receiver's own type (not a trait
  method, a `Deref` target or a same-name method on another type) whose body
  returns `self.f` directly (or a reference, copy or clone of it). Otherwise, when the test holds a strong oracle on the
  method result, the finding reads `static_unknown` with the proposed
  `static_limit_kind` `rust_state_read_path_unresolved`.
- A write through a dereferenced `&mut` parameter (`*p = v`) or through a
  `&mut` argument (`fill(&mut v, 7)` writing `vec.push(..)` in the owner)
  needs parameter-to-argument aliasing. Until that exists the finding reads
  `static_unknown` with the proposed `static_limit_kind`
  `rust_mut_reference_alias_unresolved`.

### Decisions

Steven delegated these choices on 2026-10-04 ("make reasonable documented
decisions and proceed"). Each records the adopted option, why, and the
rejected alternative. Any can be reversed later without touching the rest.

1. **Family.** Adopted: `field_construction`, matching the Python and
   TypeScript previews and reusing the `FieldValue` discriminator.
   Rejected: `side_effect` with sink `state_write`.
2. **Getter credit.** Adopted: resolved-body rule above, fail closed as
   `static_unknown`. Rejected: credit on a name match (`count()` for
   `count`), which a getter returning another field would fool.
3. **Unread writes.** Adopted: `reachable_unrevealed` when no oracle reads
   the receiver after the call, matching constructed fields. Rejected:
   keep them non-actionable until the read set is established another way.

4. **Repository seam (#11398).** Adopted: a field write the diff rule reads as
   the owner's last word on one plain `self` field (`assigned_field_path`)
   has a `field_construction` repository seam whose required check is that
   field (`count` for `self.count += 1`). The seam is graded only by the diff
   probe's own exact-read rule (`assigned_field_read_confirms`): an
   `assert_eq!` that reads the whole field from the binding that ran the
   owner, after the call, with a non-default expected value, in a test that is
   neither `#[ignore]`d nor `#[should_panic]`. A sibling-field read, a read on
   another binding, a later write and no read never credit it. The owner must borrow
   its receiver (`&self`, `&mut self`, `self: &Self`): a by-value receiver
   (`self`, `mut self`, a builder's `fn retries(mut self, n) -> Self`) writes a
   moved copy, and for a `Copy` type the test's binding keeps its old field,
   so no read of that binding confirms the write. Such a write stays unjudged;
   ripr cannot yet confirm it through the value the call chain returns. `fixtures/rust_copy_builder_field_write`
   pins this in the RIPR-SPEC-0108 honesty corpus. The guidance follows the receiver: for a borrowed
   receiver the hover, the agent packet's `missing_oracle_shape`, a related
   test's evidence-record `upgrade_suggestion` (#11726) and the
   hand-written step say to assert the field on the value the method was called
   on; for a by-value receiver they say to assert it on the value the call
   returns (the stub refusal is `field_written_by_value`, not
   `field_written_in_method`); when the receiver mode is not recorded they name
   neither value. Repository
   scope resolves no `self` methods, so a later `self.m()` call counts as a
   possible write and the write gets no seam. A field this file declares
   plain `pub` gets the seam. A private or `pub(crate)` field is observed
   through a getter or `Display`, so a missing direct read is not a gap a test
   can close and the pilot ranking would recommend a well-observed setter
   (bytesize's `format` setters displaced confirmed picks); its write gets a
   seam only when the start policy below holds over the owner's related tests
   (#11870), so a getter-only or unread write stays ungraded. The owner's file
   must declare the field on the owner's impl type, once, and every related
   test that reads it weakly must be able to name it: a private (or scoped
   `pub(super)` / `pub(in ..)`) field from the declaring file, a `pub(crate)`
   field from any file under the same library `src/` (never `tests/`,
   `benches/`, `examples/`, `src/bin/` or `main.rs`, which are other crates).
   An undeclared or ambiguous declaration withholds. A builder's tail `self` hands the
   value to the caller; it is not a later write, for the diff probe and the
   seam alike. A field write starts a repair from a weak read only
   (#11870); otherwise `ripr check` and `ripr repair` both refuse with "a
   test assertion that checks the changed field value" instead of "touch no
   code". The one start policy is `assigned_field_weak_read_start`, asked by
   the finding's class (a weak read keeps `weakly_exposed` instead of
   abstaining to `static_unknown`) and by the seam's `FieldValue` missing
   discriminator, so the two commands start the same gap. It holds only when
   the owner borrows its receiver; no related test is `#[ignore]`d or
   `#[should_panic]`; no assertion confirms the write; a test that calls the
   owner directly reads `<binding>.<field>` as one whole side of a relational
   check (`>`, `<`, `>=`, `<=`, `!=`) or `assert_ne!`, against a side that
   does not name the binding, from the binding it ran the owner on, under the
   confirming read's binding guards; and nothing else in a related test body can be
   the exact check these rules do not place: no other statement, assertion or
   not, names the field or uses the binding except as the owner call or its
   `let` (an alias, a helper call, a destructure, a move, an `if`/`panic!`
   check withholds); every related test that establishes reach is itself a placed weak
   read (a direct caller; an observer through a getter, `Display` or `Debug`,
   a helper-held assertion, an `if`/`panic!` or `Err` check, an aliased,
   iterated or closure receiver, a call through a helper or a test with no
   assertion withholds), and the owner's name is mentioned nowhere else in the
   index: the identifier occurs, outside a `fn <name>` definition, exactly as
   often in the raw text of every indexed file as in the placed weak-read test
   bodies. Another test or helper in any file, a `macro_rules!` body, a
   doctest, an alias path (`C::bump`), a method value (`for_each(C::bump)`), a
   turbofish call, an ignored or `should_panic` test, or production code that
   mentions the name withholds; a name shared with another type only
   over-withholds. This also tightens the plain `pub` field start; the owner's `Self` type is also not a non-plain `Drop`
   type. A strong read stays "nothing to do"; no read, a
   sibling field, another binding, a later write, a by-value owner, an
   equality, a bare boolean, a getter and a private field start nothing.
   Rejected: crediting a seam by the field name alone, which any binding or
   sibling read would satisfy.

`ripr agent stub` refuses a field-write seam with its own reason
(`field_written_in_method`): the value to check is the receiver after the
call, which the stub cannot write. The `ripr check` hand-written step for it
says to call the method with an input for which old and new code store
different values and assert the changed field on the value the method was
called on (for a builder, on the value the chain returns), instead of the
struct-literal wording about a wrapper or `Err` variant.

## Required Evidence

- The reproduction reads `exposed` with a `field_construction` finding and no
  `static_unknown` finding on the line.
- A sibling-field control (`assert_eq!(c.label, "x")` only) reads
  `weakly_exposed` with a `FieldValue` missing discriminator.
- A no-read control (`c.bump();` and nothing after it) reads
  `reachable_unrevealed`.
- A getter control returning `self.count` reads `exposed`; a getter returning
  another field does not.
- A `*p = v` control reads `static_unknown` with
  `rust_mut_reference_alias_unresolved`.
- Golden drift: every finding that leaves `static_unknown` is listed with its
  new class; none reads `exposed` without a same-test read of the field.

## Non-Goals

- No interprocedural aliasing.
- No credit through `Debug`/`Display` output or logs.
- No change to `call_deletion` for `self.f = call(..)`.
- No new probe family.

## Acceptance Examples

`Counter { count: u32, label: String }`, owner `bump(&mut self)`, the diff
changes `self.count += 2` to `self.count += 1`.

1. `c.bump(); assert_eq!(c.count, 1);`: `exposed`.
2. `c.bump(); assert_eq!(c.count(), 1);` with `fn count(&self) -> u32 { self.count }`:
   `exposed`.
3. Same as 2 with `fn count(&self) -> u32 { self.other }`: not `exposed`.
4. `c.bump(); assert_eq!(c.label, "x");`: `weakly_exposed`, `FieldValue`
   missing discriminator for `count`.
5. `c.bump();` and no assertion: `reachable_unrevealed`.
6. `self.state = State::Done` (changed from `State::Idle`), test
   `c.finish(); assert_eq!(c.state, State::Done)`: `exposed`; a test
   asserting only `State::Idle` on another field: not `exposed`.
7. [abstain] `fn set(p: &mut u32, v: u32) { *p = v; }` (changed from `v + 1`), test
   `set(&mut x, 5); assert_eq!(x, 5)`: `static_unknown`,
   `rust_mut_reference_alias_unresolved`.
8. `self.items.push(x)` with argument changed, test
   `c.add(4); assert_eq!(c.items, vec![4])`: `exposed` (measured on main with
   `ripr check --diff`, sink `state_write`).
9. `c.bump(); c.reset(); assert_eq!(c.count, 0)` with `reset` taking
   `&mut self`: not `exposed`.
10. `bump` writes `self.count += 1; self.count = 0;` (first statement
    changed from `+= 2`), test `c.bump(); assert_eq!(c.count, 0)`: not
    `exposed`.
11. `bump` writes `self.count += 2; self.reset();` (first statement
    changed from `+= 3`), with `reset` setting `count = 0`, test
    `c.bump(); assert_eq!(c.count, 0)`: not `exposed`.
12. `self.lines.push(qty)` with argument changed, test
    `o.add(4); assert_eq!(o.entries(), &[4])` with
    `fn entries(&self) -> &[u32] { &self.lines }`: `exposed`. The getter
    shares no name with the field; its body resolves the read.
13. `self.held.push(qty)` with argument changed, test
    `o.hold(3); assert_eq!(o.held(), &[] as &[u32])` with
    `fn held(&self) -> &[u32] { &self.lines }`: not `exposed`. A method named
    after the field is not a read of it.
14. `self.lines.push(Line { sku: sku.to_uppercase(), qty })` with the `sku`
    initializer changed, test `o.add("bolt", 2); assert_eq!(o.lines(),
    &[Line { sku: "BOLT".to_string(), qty: 2 }])` with
    `fn lines(&self) -> &[Line] { &self.lines }`: `exposed`. The pushed
    literal is the whole `push` argument and the assertion compares the whole
    collection, so it compares every field of the pushed element.
15. `self.tags.push(Tag { label: label.to_uppercase(), weight })` with the
    `label` initializer changed, test `o.tag("rush", 1);
    assert_eq!(o.tags().len(), 1)`: not `exposed`. A projection of the
    collection does not read the pushed field.
16. `self.stock.insert(sku.to_string(), qty)` in `restock(&mut self, sku:
    &str, qty: u32)` with the key spelling changed, test
    `s.restock("BOLT", 5); assert_eq!(s.count("BOLT"), 5)` with
    `fn count(&self, sku: &str) -> u32 { self.stock.get(sku).copied().unwrap_or(0) }`:
    `exposed`. The getter looks its argument up in the written map, and the
    test passes the same key to the owner and the getter.
17. Same write in `deliver`, test `s.deliver("BOLT", 5);
    assert_eq!(s.count("NUT"), 0)`: not `exposed`. A read of another key is
    not a read of the inserted entry.
18. Same write in `place`, which returns `Err` before the insert when
    `qty == 0`, test `s.restock("BOLT", 2 + 3); s.place("BOLT", 0).unwrap_err();
    assert_eq!(s.count("BOLT"), 5)`: not `exposed`. A refused owner call
    never reaches the insert. Only an owner call whose result `.unwrap()`,
    `.expect(..)` or `?` consumes (then optionally bound to one name), or a bare call to an owner that returns nothing,
    runs the insert for certain; `.is_err()`, `.is_ok()`, `let _ = ..`, an
    unconsumed `let r = ..` and a bare `s.place("BOLT", 0);` do not count.
    The earlier `restock` also stores the expected value through a computed
    argument, which fails closed on its own, so the refused-call rule is
    isolated only by unit tests.
19. `self.stock.insert(sku.to_string(), qty)` in `receive`, test
    `l.receive("BOLT", 5); assert_eq!(l.held("BOLT"), 0)` with
    `fn held(&self, sku: &str) -> u32 { self.held.get(sku).copied().unwrap_or(0) }`:
    not `exposed`. The same key looked up in another field map is not a read
    of the written entry.
20. `self.stock.insert(sku.to_string(), qty)` in `fill`, test
    `b.fill("BOLT", 3); b.set("BOLT", 5); assert_eq!(b.count("BOLT"), 5)`:
    not `exposed`. `set` rewrites the entry between the owner call and the
    read (rule 3), so the read never sees what `fill` stored. A write on
    the read's own line before the assertion (`b.set("BOLT", 5);
    assert_eq!(..)`), an earlier call that may already store the expected
    value (`b.set("BOLT", 5); b.fill("BOLT", 5)`), a constructor that
    seeds the map, and an owner that writes the map again after the insert
    (`self.stock.insert(..)` twice, `self.bump(sku)`) count the same way.
21. `self.lines.push(Line { sku: sku.to_uppercase(), qty })` with the `sku`
    initializer changed, test `let mut expected = Order::default();
    expected.lines.push(Line { sku: "BOLT".to_string(), qty: 2 });
    o.add("bolt", 2); assert_eq!(o.lines, expected.lines)`: `exposed`. The
    expected side is a second binding that never ran the owner and is built
    only from `Type::default()` or `Type::new()` plus field paths and
    `push`, `extend` or `insert`, so it holds the value independently. The
    same shape with `Line` deriving `PartialEq` beside an unrelated type
    with a hand-written `eq` stays `exposed`.
22. Same owner, but the expected collection is built through the owner
    (`expected.add("bolt", 2)`) or by a helper that calls it
    (`let expected = expected_order();`): not `exposed`. A changed `sku`
    reaches both sides of the equality, so the test passes either way.
23. Same owner and expected collection as 21 in a `#[should_panic]` test: not
    `exposed`. The test passes exactly when the collections differ.
24. Same as 21, but the pushed element type has a hand-written `PartialEq`
    (`impl PartialEq for Line { fn eq(..) }` comparing `sku` ignoring case or
    not at all), or derives it over a field whose type does: not `exposed`.
    The equality may ignore the changed field, and the static reading cannot
    evaluate `eq`.

## Amendment (#15274 repro 6): a field write that makes a call

A changed field write whose right-hand side makes a call
(`self.balance += n;` to `self.balance += n.max(0);`) is a `call_deletion`
probe, not a `field_construction` one: the call is the change point, and the
operator mutates the whole statement away (`docs/MUTATION_OPERATORS.md`).
The removed line keeps its base-side `static_unknown` twin (#7807), since no
added probe models the replaced value.

The field read rule above now confirms a `call_deletion` probe as it confirms
a `field_construction` one, with the same direct-owner-call, import and
cross-package refusals. Deleting the statement leaves the field at its
seeded value, so a test that pins the field after a call whose result moves
it (`deposit(3)` from `5`, expecting `8`) tells the written statement from
its deletion. A test whose expected value restates the seeded field
(`deposit(-3)` from `5`, expecting `5`) cannot, and stays `weakly_exposed`.

## Test Mapping

- Existing: `fixtures/python_field_assignment_shape` (parity reference),
  `fixtures/observation_verified_side_effect`,
  `fixtures/observation_unverified_side_effect`.
- Verdict corpus: the `spec0228-*` cases in
  `fixtures/rust-verdict-corpus/cases/` for acceptance examples 1-9 and
  12-24,
  each naming its example in its reasoning and labeled with runtime mutant
  truth. Examples 10 and 11 are dead writes: every mutant of the write is
  equivalent, so they have no runtime-labeled case.
- Weak-read start (#11870): `test_grip_evidence/tests.rs`
  `a_weak_read_of_a_written_field_is_the_missing_discriminator_only_when_placed`
  (including the non-assertion checks above) and the real-binary `repair_check_recommended_start.rs`
  `a_weak_read_of_a_written_field_starts_the_repair_check_recommends`
  (positive start, the strong read as "nothing to do", and the negatives).
- Non-public fields (#11870): `classify/field_reach/tests.rs`
  (`a_declared_field_reads_its_own_visibility`,
  `an_undeclared_ambiguous_or_tuple_field_has_no_reach`,
  `a_test_names_a_field_only_where_its_visibility_reaches`), `crates/ripr/src/analysis/seam_inventory/tests.rs`
  `a_private_field_write_is_graded_only_when_declared_here_and_read_weakly`
  (declared here and read weakly; struct declared in another file, unread field
  and a same-named second struct are ungraded), and the real-binary
  `repair_check_recommended_start.rs`
  `a_weak_read_of_a_private_or_crate_field_starts_only_where_the_test_can_name_it`
  and `a_second_test_that_observes_the_write_another_way_withholds_the_start`
  (a getter, `to_string`, `format!("{c}")` or `Debug` read in a second test of
  the owner withholds, for private and plain `pub` fields),
  `every_test_that_runs_the_owner_must_be_a_placed_weak_read` (a helper-held
  assertion, an `if`/`panic!` or `Err` check, an aliased, iterated or closure
  receiver, a non-direct call through a helper, an alias UFCS path, an
  inferred-type runner, a turbofish call, a method value, a four-hop helper
  chain and a `macro_rules!` body each withhold, for private and plain `pub`
  fields), and `crates/ripr/src/analysis/seam_inventory/tests.rs`
  `any_other_mention_of_the_owner_name_withholds_a_private_field_seam`, `field_reach/tests.rs`
  `mentions_count_every_use_of_the_name_but_not_its_definition` and
  `a_cancelled_inventory_reports_the_cancellation_from_field_admission`.
- Unread write beside neighbours and loop-held receiver calls (#6485):
  `crates/ripr/tests/field_write_loop_and_unread.rs` (positive
  `reachable_unrevealed`, the abstaining controls including a reference
  alias, a moved-in binding and a consumed result, loop reach, plain and
  tuple loop patterns that bind the receiver, and no credit for an exact read
  after a loop that may not run), `field_write_seam.rs`
  `no_read_beside_an_asserting_neighbour_is_not_a_repair_start`, and the
  verdict corpus `grid-delete-*` cells.
- Planned: probe extraction unit tests for `=` and `op=` on field paths.
- Probe boundary (#6676, #6675): `crates/ripr/src/analysis/probes/lexical/tests.rs`
  `let_binding_type_annotations_are_not_field_construction` and
  `struct_literal_fields_keep_field_construction_beside_let_bindings` keep a
  `let` binding's `: Type` annotation out of `field_construction` while real
  struct-literal fields keep it;
  `colons_in_strings_and_comments_are_not_field_construction` (#6578) keeps
  a colon inside a string or comment (`format!("{:<8}{:>6}\n", ..)`,
  `println!("total: {}", t)`) out of `field_construction`, so a spurious
  field probe cannot turn a credited format-call line into a gap
  (verdict corpus `lib-pretty-render-shadowed-assert-eq`); `crates/ripr/src/analysis/probes/diff/tests.rs`
  `reordered_replacement_does_not_repeat_the_removed_static_unknown` drops the
  removed side's `static_unknown` for a pure operand reorder only when the
  added side's probe carries the removed text as its `before`.

## Implementation Mapping

- `crates/ripr/src/analysis/syntax/ra.rs`: emit an assignment shape for field
  paths.
- `crates/ripr/src/analysis/probes/diff.rs` and `lexical.rs`: map it to
  `field_construction`; stop the `static_unknown` fallback for that span.
- `crates/ripr/src/analysis/classify/activation.rs`: receiver read after the
  owner call; `FieldValue` for sibling reads.
- `crates/ripr/src/analysis/classify/propagation_witness.rs`: field-path
  receivers for collection writes.

## Implementation Status

- Collection writes on a field path (`self.f.push(..)`, `self.f.insert(..)`)
  are implemented for side-effect and call-deletion probes (#7131 lane):
  `field_collection_write_path` and `assertion_field_collection_reads` in
  `propagation_witness.rs`, `field_collection_observer_confirms` in
  `reveal.rs`, `getter_plainly_reads` in `builder_override.rs`. One side of
  the assertion (either operand of `assert_eq!`) must read the field from
  the binding the test called the owner on, on a later line, with no
  `let` shadow or plain `binding = ..` assignment of that name after the
  call (on the call's own line too); comments and strings never count as
  the call, and neither does a call inside a nested block, branch, loop or
  closure of the test. The other operand of the `assert_eq!` must not name
  that binding (`assert_eq!(o.entries(), o.entries())` cannot fail). A count
  (`.len()`, `.is_empty()`) confirms only a deleted write
  (`call_deletion`), since a changed argument leaves the count alone. A getter confirms only when it is an inherent method whose body
  is `self.f`, `&self.f`, `&self.f[..]`, `self.f.clone()` or
  `self.f.as_slice()`.
- An empty-collection expectation is implemented (#8051, #8141 review):
  `assertion_expects_empty_collection` in `propagation_witness.rs` and the
  `empty_after_skipped_push` cap in `reveal.rs` recognize
  `assert_eq!(p.log, vec![])` (either operand, `vec![]`, `Vec::new()`,
  `Vec::<T>::new()` or `[]`), `assert_eq!(p.log.len(), 0)` and
  `assert!(p.log.is_empty())` (the receiver must be a plain path without
  operators). When the owner may leave before the changed push
  (`owner_may_exit_before_line`, sharing `may_exit_early`, including a
  guard on the changed line before the expression), such an assertion
  neither confirms observation nor counts as a strong oracle for
  `side_effect` or `call_deletion` probes on a field collection write
  (`field_collection_write_path`, `direct_collection_mutation_receiver`):
  a test that passes with the collection empty took that exit, so it
  cannot tell a deleted or changed push from the original. Without an
  earlier exit the push ran, and a test that empties the collection again
  (`add(1); remove(1)`) can still catch a changed argument, so the
  assertion keeps its strength. Known limit: the early-exit flag is
  owner-wide, so a test that provably bypasses the exit and then removes
  the pushed value is capped with the tests that took the exit; the cap
  cannot read which path one test took. The shared `may_exit_early` also
  counts any `else`, since a `let .. else` block may exit through a
  never-typed call no token catches, so an ordinary `if/else` completed
  before the push widens the same conservative cap.
- A seeded-collection expectation is implemented (#8205, extending
  #8051): `assertion_restates_seeded_collection` in
  `propagation_witness.rs` and the `seeded_after_skipped_push` cap in
  `reveal.rs` recognize an `assert_eq!` whose expected side exactly
  restates, with whitespace removed, the collection state the test
  seeded in the binding's own construction (a struct-literal field
  entry or a bare assignment read from the test body). When the owner
  may leave before the push, such an assertion only restates what the
  collection already held, for example a seeded `vec![9]` asserted
  after a locked owner returns early, so it neither confirms
  observation nor counts as a strong oracle for `side_effect` or
  `call_deletion` probes on a field collection write. An expectation
  that differs from the seeded state (including the seeded state plus
  the pushed element, `vec![9, 1]` after `push(1)`) keeps its
  strength, as does any expectation when the owner cannot exit before
  the push or when no seeded construction is spelled out. The same
  owner-wide limit as the empty-collection cap applies: the cap cannot
  read which path one test took.
- Keyed reads of a field-map insert are implemented (examples 16-20):
  `field_collection_insert_key` and `assertion_keyed_getter_reads` in
  `propagation_witness.rs`, `keyed_field_read_confirms` and
  `owner_call_passes_key` in `reveal.rs`, `getter_plainly_reads_key` in
  `builder_override.rs`. The insert key must be an owner parameter or an
  owned copy of it (`sku`, `sku.to_string()`, `sku.to_owned()`,
  `sku.clone()`, `sku.into()`, `String::from(sku)`). One `assert_eq!`
  operand must be exactly `binding.getter(key)`, and `getter` must be an
  inherent method of the owner type taking `&self` and one parameter `k`
  whose body is `self.f.get(k)` or `self.f.get(&k)`, optionally followed by
  `.copied()` or `.cloned()` and then `.unwrap_or_default()` or
  `.unwrap_or(<literal>)`. The other operand must be a literal the getter
  cannot return for a missing key (`Some(..)` against a bare `get`, a
  literal other than the `unwrap_or` default, a non-zero, non-empty or
  `true` literal against `unwrap_or_default`): otherwise the assertion
  passes whether or not the insert ran. `assert!` and `assert_ne!` reads
  do not count. The assertion must open its line. The test binding must
  be declared in the test by a constructor of the owner type that builds
  the map field empty (`constructor_starts_empty` in
  `builder_override.rs`): `let s = Shelf::ctor(..)`, or
  `let s: Shelf = Default::default()`, where the constructor body is one
  struct literal setting the field to an empty std map or set
  (`BTreeMap::new()`, `HashMap::default()`, `Default::default()`) or
  leaving it to a `..Self::default()` or `..Default::default()` spread, or
  a delegation such as `Self::default()` to a constructor that does; the
  field must be declared as a std map or set (`BTreeMap`, `HashMap`,
  `BTreeSet`, `HashSet`), since a custom map's `Default` may seed it.
  `Shelf::default()` resolves to an inherent `default`, then a manual
  `impl Default`, then a derived `Default`; `Default::default()` always
  runs the trait implementation, so it skips the inherent method.
  A struct literal in the test, a seeding
  constructor (`Shelf::with("K", 5)`) or any other initializer fails
  closed, and so does a type name declared by more than one `struct` in
  the workspace, since methods resolve by bare type name. The binding must
  be declared once, at the test's top level (no shadowing `let`, none in a
  nested block). Methods resolve to the one inherent definition outside
  tests; a test-only twin (`#[cfg(test)] impl Shelf { fn count .. }`)
  fails closed. An accepted owner call before the read must pass the same key in the insert
  key's argument position: a literal, or an identifier the test does not
  name again between the call and the read. The call must run to
  completion: a bare statement when the owner returns nothing, otherwise
  ending in `.unwrap()`, `.expect(..)` or `?`, then optionally bound to one
  name the test uses again before the read only as a whole first or last
  operand of an assertion (`assert_eq!(receipt, ..)`): any other use of a
  returned `&mut Self` could rewrite the entry. No `return` may come anywhere in the test
  before the read (a platform skip passes without reading). Rule 3 holds for keyed reads: between that call and the read the
  test may name the binding only as `binding.getter(..)` through the
  verified getter. Between the declaration and the owner call, every
  statement that names the binding must be a plain call
  `binding.m(<literals>)`, optionally ending in `.unwrap()`, `.expect(..)`
  or `?`, none of whose literal arguments equals the expected value under
  any spelling (`7`, `7u32`, `7_u32`), to an inherent method whose body,
  and every `self.m(..)` helper it calls, spells no literal equal to the
  expected value, hands neither `self` nor `&mut self.f` to other code, and
  otherwise only reads it (`.get`, `.contains_key`, `.len`, `.is_empty`) or
  writes it as `self.<path>.insert(k, v)` or
  `*self.<path>.entry(k).or_insert(0) += v` (or `.or_default()`) with `v` a
  parameter that is neither `mut` nor rebound in the body, used as is or
  through `.clone()` / `.to_owned()` (a conversion such as `.into()` turns
  `true` into 1); a helper is
  followed only when every argument it receives is a parameter or a literal;
  the method and its helpers write the field at most once, and no body
  holds a macro call, loop or closure (`method_cannot_store` in
  `builder_override.rs`). An accumulating call (`+=`) must be the only
  earlier call that writes the field, since it adds to whatever another
  call stored (`s.add("K", 2); s.add("K", 3)` reaches 5). A constant, another
  field or a function result in value position (`SEED`, `self.base`,
  `five()`, `self.<path> = Self::defaults()`, `let qty = SEED;`,
  `self.put(k, SEED)`) or a nonzero `or_insert` start fails closed: `s.set("K", 5)`,
  `s.set("K", v)`, `seed(&mut s)` or `s.load_defaults()` storing `("K", 5)`
  before `s.put("K", 5)` may already have stored the expected value. The insert must be a top-level statement of the owner
  (`self.<path>.insert(..)` outside any branch, loop, block or closure),
  and elsewhere the owner may touch `self.<path>` only through
  `.get(..)`, `.contains_key(..)`, `.len()` or `.is_empty()`, directly or
  through the `self.m(..)` helpers it calls (`owner_touches_field_only_at`
  in `builder_override.rs`); a second insert, an `entry(..)` update, a
  bare `self` or an unresolved helper fails closed. The key parameter must
  not be rebound in the owner body, and a `#[should_panic]` test never
  confirms. A field's collection type counts as std only when spelled
  `std::collections::X`, or imported bare from `std::collections` without
  `as` in the struct's own module while no other import, item, alias or
  generic parameter in the file reuses the name (a local `BTreeMap` with a seeded `Default` fails closed). A
  stored value computed from several parameters (`insert(k, a + b)`) is
  not a parameter and fails closed (#7988).
- Argument-free field reads enforce rule 3 and refuse `#[should_panic]`
  tests (#7976): between an accepted owner call and the read, the binding
  may appear only as the read's own getter call or as a read-only access of
  the written field (`o.log`, `o.log.len()`); `o.reset_to(..)`,
  `o.log.clear()`, `o.log = ..` or `touch(&mut o)` in between withdraws the
  credit unless a later owner call restores it. Not yet implemented, all
  failing closed: the `static_unknown` fallback with
  `rust_state_read_path_unresolved` for a strong oracle on an unresolved
  getter, which reads `weakly_exposed` instead (example 13); reads that are
  not a compared side (`let items = &c.items;` then an assertion on
  `items`, `assert!(!c.items.is_empty())`, `c.items.iter().any(..)`), an
  owner called as `Basket::add(&mut c, 4)` or through a helper, and
  `prop_assert_eq!`/`debug_assert_eq!`. A whole-value comparison of the
  receiver keeps the effect-observer path (RIPR-SPEC-0094 Part D).
- A field of a struct or enum literal pushed onto a field collection is
  credited (#7131): `pushed_literal_collection_path` and
  `assertion_whole_collection_equality` in `propagation_witness.rs`,
  `pushed_collection_compared_whole` in `activation.rs`. The literal must be
  the whole argument of `self.<path>.push(..)`, the push a top-level
  statement of the owner body (not in a branch, loop, block or closure),
  and the changed initializer must occur once on its line. Nothing later in
  the owner body may write the field: a use of `self.<path>` other than
  another `push`, a use of a parent field of `<path>` (`self.state` for
  `state.log`), a bare `self` (`*self = ..`, `reset(self)`), or a call
  `self.m(..)` whose inherent body, followed through further `self` calls,
  may do so; an unresolved method counts as a write. The assertion must be
  an `assert_eq!` whose one operand is the whole collection (`inv.log`,
  `inv.history()`, optionally borrowed) read after the owner call as above,
  and whose other operand does not name that binding. Either operand may
  be the read. The test must call the owner on nothing but that binding (no
  `other.add(..)`, `Order::add(&mut other, ..)` or chained
  `Order::new().add(..)`): a value built through the owner may carry the
  changed field into the other operand. From the first owner call to the
  assertion the test may neither write through nor copy the binding
  (`binding_untouched_after_owner_call` in `reveal.rs`): every owner call
  is a bare statement (optionally ending in `.unwrap()`, `.expect(..)` or
  `?`, never bound or chained), the assertion starts its line, and any
  other statement between may name the binding only as a plain field read
  that is a whole argument of `assert!`, `assert_eq!` or `assert_ne!`, with
  no block, closure or nested macro other than `vec!` or `format!`. Projections
  (`.len()`, `[0].qty`, `.iter().map(..)`), `assert_ne!`, literals built in
  a local and pushed later, `insert`, and a push preceded by another
  statement on its line are not credited and keep the missing field-value
  fact. A pushed element type with a hand-written `PartialEq`, or whose
  definition embeds one (followed four levels deep, `custom_eq.rs`), is not
  credited: its `eq` may ignore the changed field. A literal whose type has no
  `struct` or `enum` definition in the workspace (`Self`, an alias, a macro)
  fails closed the same way. So does an embedded field type that no workspace file defines and
  std does not own (`outside::Sku`, also inside `Vec<..>`/`Option<..>`): its
  `PartialEq` may live in a dependency the index does not read (#10684). The
  item's own generic parameters, enum variant names and discriminants,
  attributes and array lengths are not field types. A std/core container or
  string (`String`, `Vec`, `Option`, `Box`, ..) keeps the credit only as a
  bare name no non-std `use` imports (including an alias or a glob from
  outside the workspace's own paths) or as a path rooted at `std`, `core` or
  `alloc`: `outside::String` is a foreign type that shares a std basename and
  fails closed. A braced `use` group is read leaf by leaf with its prefix, so a std path
  beside a foreign one (`use {std::io, outside::String};`) does not hide
  the foreign import and a std-only group (`use std::{fmt, path::PathBuf};`)
  keeps the std reading. Derived `PartialEq` is taken to compare every
  field. In reveal the credit also needs the expected side to be a second
  binding built by hand (example 21), outside `#[should_panic]` tests.
- Field assignments (`self.f = ..`, `self.f op= ..`, every compound
  operator) on a field path rooted at `self` are probed as
  `field_construction` in diff scope (`field_assignment_path` in `ra.rs`)
  when the whole assignment sits on one line, every field name is a plain
  ASCII identifier (not `self.0`, `self.r#type` or a non-ASCII name), and
  the right-hand side contains, at any depth, no call, method call, macro,
  closure, `?` or `.await` (those keep `call_deletion` and their other
  probes, per the Non-Goals) and no choice between values (`if`, `match`, a
  comparison, `&&`, `||`; those keep their predicate probe). Other
  assignments read as before. Repo-scope seam inventory skips these shapes
  (`build_seam_from_shape` in `seam_inventory.rs`): its grading does not
  apply the read rule below. So a `reachable_unrevealed` finding on one has
  no repo seam, and `ripr agent stub --at` cannot target it yet.
- One is credited through the same read rule as a pushed literal
  (`assigned_field_of` and `pushed_collection_compared_whole` in
  `activation.rs`): an `assert_eq!` whose one operand is the whole field,
  read directly or through a getter whose body returns it, from the binding
  the test called the owner on, after that call. The assignment must occur
  once on its line and start a top-level statement of the owner body, and
  nothing later in the body may write the field (`assigned_field_path` in
  `propagation_witness.rs`). That later-write check is `may_write_field`
  above, which is narrower than rule 1: it allows later reads of other
  fields, macro calls and closures that do not name the field, and `self`
  calls whose bodies do not write it. Nothing earlier in the body may leave
  before the assignment (`return`, `?`, `let .. else`, `break`,
  `continue`, any macro call including ones that cannot exit such as
  `vec!` or `println!`, `assert`, `.unwrap(`, `.expect(`), the
  right-hand side may not branch, and the asserted value may not be one a
  field usually holds before any write (`0`, `0 as T`, `T::MIN`,
  `T::ZERO`, `false`, `None`, `""`, an empty `String` or `Vec`, a
  `default()`), since deleting the assignment would leave it in place.
- When no related test holds any assertion, the finding reads
  `reachable_unrevealed` (Decision 3). Every weaker reading (`assert!(c.f
  == ..)`, `assert_ne!`, projections, helper assertions, whole-value or
  `Debug` comparisons of the receiver, a later read through another method)
  reads `static_unknown` with `static_probe_unknown` instead of the
  `weakly_exposed` that Behavior describes
  (`ClassifiedProbeEvidence::class` in `classifier/evidence.rs`), failing
  closed until those reads are established. Two reads are established and
  keep `weakly_exposed`: a relational read under the #11870 start policy,
  and (#12771, examples 3, 4 and 6) a test with at least one `assert_eq!`,
  `assert_ne!` or `assert!` that reads only other declared fields of the
  receiver that ran the owner (`assert_eq!(c.label, "x")`), or a getter
  whose body plainly returns another field (`c.count()` returning
  `self.other`), under the same policy's guards: every reaching test calls
  the owner directly and exactly once on that receiver (a second run could
  carry the first write into a sibling), the field is named nowhere else in
  the test, the receiver is used only as `<binding>.<declared field>` or
  such a getter call in that assertion, no other method or `&mut` use of it
  comes between the call and the read, no assertion macro is rebound, and
  the owner's name is mentioned nowhere else. A test with any assertion on the
  receiver that this scan does not place (a method on a sibling, a chained
  projection, a float or range literal beside the binding) keeps abstaining (`assigned_field_gap_is_placed` and
  `sibling_field_read` in `classify/activation.rs`). Such a read holds no
  weak read of the field to strengthen, so it starts no repair, like a test
  with no assertion. Writes through `*p`, a
  local binding or a non-`self` receiver are not probed.
- Known limits shared with other probe families (#8051, #7638): a test
  whose only oracle is a manual `if .. { panic!(..) }`, a
  `debug_assert_eq!` or an unrecognized assertion macro (`assert_that!`,
  `check!`, `prop_assert_eq!`), or whose owner asserts on the field itself,
  reads `reachable_unrevealed`; an assertion that only runs in a dead
  branch, an empty loop or a `#[should_panic]` test still credits; and a
  non-default pre-call value equal to the asserted one
  (`self.count = self.count.max(1)` with `count` already 5) still credits.
  #14407 narrows that limit: the exact read refuses when the test's latest
  `let` struct literal for the receiver gives the field the expected value
  (or a shorthand or `..base` value it cannot read), or a plain
  `recv.f = <expected>;` precedes the read. Reveal's use of this read (the
  confirmation that needs no token match on the field name) also requires
  the receiver's single `let` to be a visible struct literal: a constructor
  or helper initializer (`Counter::new()`) may already leave the expected
  value, so it gets no such credit. That literal must name the field with a
  plain literal, the assertion's expected operand must be a plain literal of
  a different value (a `const`, variable, expression or another binding's
  field may equal the seed), and before the read the receiver may appear
  only in its `let` and as the receiver of bare `recv.<owner>(..);`
  statements; a setter, reassignment, `&mut recv` alias, `mem::replace` or
  earlier assertion refuses, and an owner call inside a branch never counts
  as the call that precedes the read. The owner must touch its receiver
  only through plain field accesses and name the written field once (the
  changed write): an earlier write of that field, a `self` method call or a
  bare `self` refuses, since it may already leave the asserted value. Activation and the repository seam keep
  reading constructor-built receivers and do not read the constructor's
  field values. The
  same read also refuses when a test outside the owner's file declares or
  aliases a type named like the owner's impl type anywhere in that file, or
  when a test in the owner's own file shares it with a second declaration,
  alias or `use .. as` rename of that name. Reveal's short-field credit also
  needs the test to bind the owner's own type by name: the owner's `impl`
  is a top-level item of a file that declares the name once, before the
  owner; an import of the name spells `super::Name` or
  `crate::<owner module path>::Name` in the owner's file and
  `krate::<owner module path>::Name` elsewhere (or `krate::Name` when the
  library root declares it or re-exports it from the owner's module); a glob
  is `super::*` or `crate::<owner module path>::*` in the owner's file, or
  `krate::*` elsewhere when the root binds no other type of the name; any
  other glob refuses, in-crate ones included, since the module it reaches may
  re-export (`pub use dep::*;`) another type of the name; a test in another
  file that imports neither the name nor a glob spells the name only
  path-qualified (a bare name there may be a macro-made type); and
  `krate::Name { .. }` is spelled only when the root names the owner's type.
  A raw spelling (`r#n`, `r#Counter`) is the same identifier for every one of
  these scans. The owner's module is read from its file path, so any
  `path = ..` attribute in the indexed sources (plain or inside `cfg_attr`)
  withdraws the module-path routes. When the owner writes a plain literal (`self.n = 1;`), the expected
  literal must not differ from it, since such an assertion fails with or
  without the write. A workspace with a visible non-empty `Drop` impl, or a
  source that does not parse cleanly, gets no such credit, since a `Drop` that
  ends the process during unwinding can turn the failing assertion into a
  pass; a macro-generated `Drop` impl is not read. A same-named type elsewhere in
  the workspace that the test does not bind does not withdraw the credit. A
  crate-qualified struct literal receiver (`krate::Ty { .. }`) is typed by
  its latest `let` and refused when the test holds a second `let` of that
  binding name, whose block scope the text reading cannot place.
- Example 5 beside asserting neighbours is implemented (#6485):
  `assigned_field_is_unread` and `runs_owner_and_reads_nothing` in
  `activation.rs` place a write whose every reaching test holds no assertion
  fact, invokes no macro outside the transparent set, names the written field
  nowhere, and ends with one bare `binding.owner(..);` whose result nothing
  consumes (no `.unwrap()`, `.expect(..)` or `?`) on a binding declared once
  by an owned type-path construction that borrows nothing. The classifier
  then reads observe and discriminate as `no`, so the class is
  `reachable_unrevealed` (Decision 3) even when file neighbours assert on
  other fields; those neighbours are not a weak discriminator (verdict corpus
  `grid-delete-none`). It is never a repair start: the seam's
  missing-discriminator fact stays with `assigned_field_weak_read_start`. A
  later statement (a helper taking the binding or an alias's target), a
  reference or moved-in binding, a consumed result, a format capture, a field
  read, an opaque macro or a second owner call keeps the abstention.
- A receiver call inside a `for` loop whose pattern does not bind the
  receiver name relates as `direct_owner_call` through the binding visible
  around the loop (`visible_receiver_binding_names_type` in
  `related_tests.rs`, #6485). This changes reach only: observation rule 1
  still needs an owner call that runs before the read at the test body's top
  level, so `grid-delete-table` (the call runs `0..times` times over table
  rows ripr does not evaluate) and `grid-delete-property` (a relational
  read after a `let before = stats.reads` snapshot inside the loop) stay
  abstained, and `grid-delete-helper` (the call sits in a looping
  `check_*` helper) is not yet reached.

## Metrics

- `rust_field_write_static_unknown`: changed field assignments that read
  `static_unknown` without a named limit; must be zero.
- `rust_field_write_direct_read_credit`: field writes confirmed by a same-test
  exact read of the field.
