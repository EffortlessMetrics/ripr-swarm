# RIPR-SPEC-0229: Match-arm selection names the unselected arm

Status: accepted

Owner: product / analysis

Created: 2026-10-04

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #5432 (a proposed unknown-not-a-gap rule 3 withheld the canonical
  sibling-arm gap; that rule was dropped, #6666)

Linked PRs:

- #5416 (unknown, not a gap, RIPR-SPEC-0240; its proposed rule 3
  `rust_oracle_target_unresolved` was dropped, #6666)
- #5638 (first implementation; see Implementation Status)

Support-tier impact:

- No tier change. A Rust `match_arm` finding whose related tests provably
  select a different arm keeps its gap and names the arm that no test selects.
  A finding whose related test provably selects the changed arm and pins the
  result exactly can read `exposed`. Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No schema version bump. The missing discriminator reuses the existing
  `MissingDiscriminatorFact` (`value`, `reason`) and the existing
  `Missing check value:` entry in `Finding.missing`.

## Problem

ripr never decides which arm a test input selects. For a changed `match_arm`
probe, reveal confirms only when an identifier after `::` in the probe text
(the arm pattern, plus the body on the lexical path) appears somewhere in an assertion, or when a string-literal arm equals a
direct owner-call argument (`analysis/classify/reveal.rs`,
`match_arm_variant_tokens` and `owner_call_literals`). Activation produces no
missing discriminator for the `match_arm` family
(`analysis/classify/activation.rs`, `missing_discriminator_facts` handles
predicate, error path and field construction only). Observed owner arguments
lose their wrapper, so `reason(Some(5))` is recorded as `x = 5`.

Three wrong outcomes follow:

1. **Correct gaps abstain.** `fixtures/match_arm_blind` has one test,
   `assert_eq!(reason(Some(5)), 6)`, and an added `None => 0` arm. No test
   selects `None`. With no named missing discriminator the gap has no
   stated cause, and a rule that withholds a strong nearest oracle without one
   (#5416's proposed rule 3, `rust_oracle_target_unresolved`, dropped for this
   reason in #6666) reads the real gap as an analyzer limit.
   #5432 counts 24 findings across the `match_arm_*`,
   `error_path_diagnostic_*` and `owner_return_pin_identity_traps` fixtures
   on the same route.
2. **Selected arms never credit.** `assert_eq!(reason(None), 0)` pins the
   changed arm exactly and still reads `weakly_exposed`, because `None` has no
   `::` token. Option and Result constructors, integer, char and bool
   literals, ranges, bindings, tuples and `_` never confirm, whatever the
   input. RIPR-SPEC-0093 records this as an accepted failure mode.
3. **An expected-side token confirms a sibling arm.** For
   `match k { Kind::A => Kind::B, Kind::B => Kind::A }` and the test
   `assert_eq!(f(Kind::A), Kind::B)`, a change to the `Kind::B =>` arm is
   confirmed by the `B` on the expected side, although the input selects the
   `Kind::A =>` arm.

## Behavior

### Selection facts

For a changed `match_arm` probe, activation collects every related test's
owner calls whose scrutinee is a parameter of the owner (or, by decision 6,
one integer `/` or `%` of it by a literal), or a tuple of two or more
distinct plain parameters (`match (a, b)`, #17419), not shadowed or
reassigned before the `match`. Each call is either resolved (its argument is
statically resolved, below) or unresolved; an unresolved call is kept as a
blocker, never dropped. A resolved call **provably selects** an arm when, in
source order,
every earlier arm provably does not match the argument and that arm provably
does.

For a tuple scrutinee the call's input is the tuple of the arguments at
those parameter positions, and a tuple alternative is judged component by
component: it matches when every component provably matches, does not match
when some component provably does not, and is otherwise unknown. An arity
difference, or a component that cannot be read, stays unknown. Without
component-type evidence, an input component reads only as a
literal or as the prelude's `Some`, `None`, `Ok` or `Err`; another bare
name (`Zero`, `Make(1)`) may be a test-side constant or function and
cannot be read. The typed-component reading below (#19663) adds the
component parameter's declared type when it is known. A tuple that
repeats a parameter, names `self`, a field, a call or one element is not
read as a tuple scrutinee, and its arms stay unknown.
A tuple scrutinee's calls are read only in a test file whose bare
assertion macros its own parse can see: the owner's crate-root file or a
direct `tests/<target>.rs` root, with no composition provenance (the rule the
#1714 tuple witness already applies). A call in a child module file may
assert through a parent's `assert_eq!`, so it selects no arm there.

Provable matching is defined for this pattern grammar and no other:

- integer, char, bool and string literals, and ASCII byte literals, which
  are their `u8` value (`b'a'` is `97`; #18957);
- integer ranges with integer or byte literal bounds (`a..=b`, `a..b`,
  `..=b`, `a..`, `b'a'..=b'z'`);
- `char` ranges with `char` literal bounds, open or closed on either side
  (`'a'..='f'`; #20460);
- enum variant paths, qualified (`Kind::A`) or bare imported, including the
  prelude constructors `Some`, `None`, `Ok` and `Err`;
- tuple-variant and tuple patterns whose subpatterns are in this grammar,
  wildcards (`_`) or bare bindings;
- or-patterns whose alternatives are all in this grammar;
- `name @ subpattern`, which matches exactly when `subpattern` does;
- a top-level `_` or bare identifier binding, which matches every argument.
  A binding with an `@` subpattern is not a catch-all.

An arm with a guard (`pat if cond`) is not provably matched or unmatched
by an argument its pattern may match: when such an arm comes before
or is the changed arm, the call does not provably select any arm at or after the
guard. An argument its pattern provably does not match never reaches the
guard, so that arm is an ordinary miss (#22773).

An arm's body ends at its top-level `,`, at the end of its block, or, for an
unbraced `if`, `match`, `unsafe` or loop, where its last block closes and the
next pattern starts with a name, a number or `_`. When any other text follows, the
match is not read.

A resolved argument is a literal, an enum path or a constructor call of the
grammar above written in the test call itself, or an immutable `let` binding
in the same test whose initializer is one and which is not shadowed before
the call. A `let mut` binding, or one passed as `&mut` before the call, is
unresolved. Arguments from helpers, fixtures, loops,
parameters or other calls are unresolved, except the helper-lent literals
of decision 5 and the constant-row table cells of decision 7, which only
credit the selected arm.

### Naming the unselected arm

When every related test call to the owner is resolved and none provably
selects the changed arm, activation emits one missing discriminator:

- `value`: the changed arm's pattern text, without the guard and `=>`
  (for example `None`).
- `reason`: names the arm and the observed values, for example
  "No related test call selects arm `None =>`; observed `x` values:
  `Some(5)`."

Observed values keep their constructor (`Some(5)`, not `5`).

The finding keeps its gap (`weakly_exposed` when a related test holds an
oracle on the result, `reachable_unrevealed` when none does), now with a
named cause.

When the change is to the arm's pattern rather than its body, the arm is
named only when no resolved call selects it under either the original or
the changed pattern: an input that moved between arms is a discriminator.

When any related call is unresolved, or a guard blocks the decision, no
missing discriminator is named, and the finding keeps the class it would
have without one.

### Crediting the selected arm

When a related test call provably selects the changed arm and the same test
holds an admitted exact oracle on that call's result (the call itself as an
`assert_eq!` operand, or a `let` binding of the call that a later exact
assertion observes, as in RIPR-SPEC-0186 pairing), discrimination is
confirmed and the finding may read `exposed`. Selection replaces token
matching as the confirmation for that test.

This holds for a change to the arm's body. For a change to the arm's
pattern, selecting the changed arm is not enough, because an input inside
both the original and the changed pattern runs the same arm either way.
Credit then needs a resolved call whose selected arm differs between the
original and the changed `match`, two arms whose results are provably
unequal values, and a same-test exact oracle on that call's result. Results
are provably unequal only when both are literals, or enum paths or
constructors of literals in the grammar above, with different values. Any
other result expression (`1 + 1` against `2`, a call, a binding) gives no
credit, because different text can compute the same value.

### Exact pattern pins through a local `assert_matches!` (#6616)

A test may pin the owner's result with a test-local macro instead of
`assert_eq!`:
`assert_matches!(parse_unit("q"), Err(UnitError::Unknown))`. Such an
assertion confirms a selected arm only when ripr can read from source that
it fails on any other value (`crates/ripr/src/analysis/syntax/pattern_pin.rs`):

- the test's file defines exactly one macro of that name, a `macro_rules!`
  with no attributes in a module enclosing the test and before it, imports
  nothing of that name, has no `macro_use` and no item-position macro call;
- the macro's first rule takes exactly `$v:expr, $p:pat` (optionally
  `$(,)?`) and the invocation is exactly one expression and one pattern, so
  that rule is the one that runs; its transcriber is `match $v { $p => {}
  <catch-all> => panic!(..) }` (or `unreachable!`), and the panic arguments
  cannot leave the test;
- the test is a plain `#[test] fn` with no parameters or return type, the
  invocation is a top-level statement, and every earlier statement is on an
  allowlist that completes or fails the test (a plain `let` or expression
  built from calls, paths, literals and operators, a standard assertion
  macro, another admitted `assert_matches!`);
- the pattern is exact (constructors, paths, literals, tuples; no binding,
  `_`, `..`, range, alternative or reference), and the value operand is a
  direct owner call whose input selects the changed arm;
- the shared owner-pin binding authority finds no visible rebinding of the
  standard macros the pin relies on (`panic`, `stringify`, earlier
  assertions).

Anything else leaves the assertion to the token rule. Any invocation
delimiter takes the same rule, so it opens no other credit path.

### A result read through an always-called closure or nested `fn` (#6649)

A test may hand the owner's result to a local closure or nested `fn` and
assert on the parameter:

```text
let check = |status: Status| {
    assert_eq!(status, Status::Complete(5));
};
check(header(&[1, 3, 0, 0, 0]));
```

The assertion credits the arm when the call's argument is exactly a direct
owner call whose input selects it. A `macro_rules!` test generator that
expands to this shape is read the same way. Every condition must hold:

- the closure (`let name = |p| ..`) or nested `fn name(p: T)` is a statement
  of the test's own top-level block, with one named parameter. An `async`
  closure and an `async`, `const`, `unsafe` or generic nested `fn` refuse;
- the assertion is the only one of its text in the test, and is an unqualified
  `assert_eq!` (`std::assert_eq!` does not credit) comparing the bare parameter
  with an expected expression built only from literals and constructors:
  tuples, arrays, references, struct literals, variants of an enum the owner's
  or the test's file declares, tuple structs they declare, and `Some`, `Ok`,
  `Err` and `None`, recursively. Any other path refuses (a `const`, `static`,
  associated constant or variable), as does any other call or macro: the owner
  may have computed that value, which then moves with the arm. This is
  stricter than the direct `assert_eq!(owner(..), expected)` reading, which
  does not inspect the expected side beyond the owner's name;
- the closure or `fn` body is that assertion, or a block holding only
  `assert!`, `assert_eq!` and `assert_ne!` statements, before and after it;
- a file that defines or imports an assertion macro name the test invokes
  (`assert!`, `assert_eq!`, `assert_ne!`), where that definition or import
  binds it for the test, refuses. A site that only may rebind the name (a
  foreign glob, an unresolved `#[macro_use]`) does not refuse;
- the name appears only in its definition and in top-level `name(argument);`
  calls, so it is never passed away, rebound or called under a condition or
  loop;
- a closure counts only calls after its `let`; a nested `fn` is hoisted, so a
  call before its item counts;
- nothing that runs may leave the test or never return. Every assertion
  operand (message arguments included), every call's argument and every
  earlier `let` initializer must be a literal, a path, a tuple, array,
  reference or struct literal of such parts, or a constructor call over them:
  a variant or tuple struct that the owner's or the test's file declares, or
  `Some`, `Ok` or `Err`, read as in the expected expression. Any other callee
  refuses whatever its case, such as a `const`, `static` or renamed import
  that holds a function. A call's argument may also be a direct owner call
  over such inputs, and a `let` may hold a closure literal. Any other
  function or method call, a macro, an operator other than a
  negated literal, a block, branch or loop, `return`, `?` or `break` refuses;
- before each call stand only such `let`s, items other than macro calls, such
  assertions and other such calls;
- every assertion in the test block or the closure carries at most one
  message, a string literal whose every `{` is escaped as `{{` and which has no
  `\x` escape, and no further argument: a failing assertion would run the
  formatting impl of anything it formats;
- no indexed file hand-implements `Drop`, `Debug`, `Display` or `PartialEq`
  for a type that the owner's file, the test's file or the test names. Such an
  impl runs without a statement showing it (`let _ = Guard;` drops at once,
  a failing assertion formats its operands) and may exit with success, or make
  the assertion hold for any result. The impl's trait is matched by its last
  path segment, and a `use` that renames one of these traits (`PartialEq as
  Equal`) in any indexed file refuses too, since an impl under the new name
  does not spell it. Derived impls do not count. This is
  stricter than the direct `assert_eq!(owner(..), expected)` reading, which
  credits beside a hand-written `PartialEq` or `Debug`. Not seen: an impl a
  macro writes, one from outside the indexed files, and one for a type those
  files and the test never name;
- the body holds no attribute, `use` or `macro_rules!`, and the test is not
  `should_panic`.

The direct path's identity gates apply as in decision 7. An owner result bound
with `let` and asserted later is not read by this rule.

A slice pattern (`[1, len, ..]`) is judged against an array-literal input
(`&[1, 3, 0]`) by length and literal elements. Its elements are literals,
`_` or plain bindings, with at most one `..`; any other element, a
non-literal input element or a repeat array (`[0; 4]`) reads as unknown.

A lowercase binding in a pattern is unreadable when an item macro may declare
a constant of that name. A macro call or `macro_rules!` inside an inline
`#[cfg(test)]` module that holds no function of the owner's name cannot, unless
the module is `#[macro_use]` or exports a macro.

### Selection outranks tokens

When every related call is resolved and none selects the changed arm, a
variant token in an assertion does not confirm the arm. This closes the
expected-side confirmation in Problem item 3. When any related call is
unresolved, token matching does not confirm the arm either: only a resolved
selecting call with an exact oracle confirms, and otherwise the finding
stays below `exposed`.

### A variant another site still yields does not confirm

Where no selector can be compared (a removed arm, a computed scrutinee),
the token rule is all that is left, and it must not read a variant on the
arm's result side as the arm's own when the function yields that variant
somewhere else. For `"" => Unit::Byte,` removed from a function whose other
return path is `None => (n.len(), Unit::Byte)`, an assertion expecting
`Unit::Byte` passes on both trees (#20413, found on `hexyl`). So a
result-side variant that the owner body spells outside the changed arm's
line is dropped from the arm's tokens; a variant in the arm's pattern is
kept, and so is a result-side variant no other line of the owner names.
The search is by name over the owner's code with comments and strings
masked, so it fails closed: a like-named variant of another enum drops the
token too.

Known limit: a removed arm that shared its variant with another arm reads
`weakly_exposed` even when a test's input selected the removed arm
(`2 => Unit::Byte` removed, `by_int(2) == Unit::Byte` asserted, another arm
also returning `Unit::Byte`). The removed line has no selector on the new
side to compare, so the reading stays below `exposed`.

### An unchanged arm body adds no finding

When only an arm's head changed (`"warning" | "warn" => Ok(Level::Warn)`
from `"warn" => Ok(Level::Warn)`), the line carries the arm finding alone.
The arm's return value lies in text the old and new lines share, so a
`return_value` finding would ask for a discriminator of a value the edit
never touched (#7074). The same holds on any line where another parser
shape holds the whole edit, such as `if 256 <= len { return Err(..) }` from
`if len >= 256 { .. }`. A return value is kept when the edit touches it, or
when no other shape on the line holds the edit, so a changed line never
loses its only finding.

The same applies to a return value whose integer literals only changed
spelling to the same value (`"ftp" => Some(0x15)` from `"ftp" => Some(21)`,
a `_` separator, a radix): the arm finding stays and decides whether a test
notices the arm, so a listed row is credited and an allowlisted one stays a
gap, but no `return_value` finding asks for a discriminator of a value that
did not change (#6578). Text holding a string, character or macro, a
changed suffix, or a float is never a respelling.

### A guard-only edit is the guard's predicate

When an edit lies wholly inside one comparison of an arm's guard
(`n if 0 > n =>` from `n if n < 0 =>`), the line carries the guard's
`predicate` finding alone. A deleted or added conjunct (`n if a && 0 > n`
to `n if 0 > n`) is more than that comparison's edit, so the arm head
stays; an edit inside one operand of an unchanged `&&`/`||` chain is
still the guard predicate's.
Arm selection never evaluates guards, so an arm finding there can only
read unconfirmed, while the predicate's boundary pairing is the
discriminator the edit needs. The arm head is kept when the edit reaches
past the guard's predicate (a renamed binding, a changed pattern) or when
the line has no predicate shape that holds the edit.

A bare binding in a guarded arm (`p if 100 <= p =>`) holds the scrutinee's
value, so when the owner body's only `match` is on a parameter
(`match points {`), the guard's boundary reads that parameter's test
inputs and can name `p == 100` as missing. The operand stays unread when:

- the body has a second `match` keyword, however spelled (`match(other)`,
  or `match` ending its line), since the arm could belong to either;
- the binding's name appears anywhere but inside a one-line guard,
  between `if` and `=>`: on another line or in the arm body after `=>`
  (a `let`, a loop variable, a closure parameter), or in a guard that is
  not a plain expression (a block, a statement, a closure, a `let`, `for`
  or `match`);
- the parameter appears anywhere but the signature (which ends at its
  first `{`) and its `match` line, read with comments and string contents
  masked so neither hides code after it (`let points = points - 50;`, a closure
  `|points|`, a statement after the `{` on the signature line), since it
  may be rebound or shadowed before the `match`;
- the binding's name may resolve to a constant (a `const` or `static` of
  that name in the owner file, or an import of it), since the pattern then
  compares the constant instead of binding the scrutinee, or the owner
  file is unavailable, does not parse cleanly, or may declare items through
  a macro (`macro_rules!`, `include!`, a macro call at the item level of
  any module, or a statement macro inside the owner; a statement macro in
  another function scopes its items there and does not count);
- the binding is not a bare identifier.

The old line such an edit replaced (its positional counterpart, not any
line with the same text) is not probed again as deleted behavior: the
guard's predicate already carries the old guard as its `before`.

### Decisions

Steven delegated these choices on 2026-10-04 ("make reasonable documented
decisions and proceed"). Each records the adopted option, why, and the
rejected alternative. Any can be reversed later without touching the rest.

1. **Pattern grammar.** Adopted: the list above, including ranges and
   bare imported variants, because each is decidable from the pattern's
   syntax, the file's `use` imports and the argument literal alone. Rejected, narrower: literals and
   qualified enum paths only.
2. **`_` and binding arms by first-match.** Adopted: a trailing `_` is
   selected when every earlier arm provably does not match, so a change to
   `_ => 2` with only `f(Kind::A)` (selecting `Kind::A =>`) names `_` as
   missing. Rejected: never name `_`.
3. **Mixed resolved and unresolved calls.** Adopted: any unresolved call
   blocks the "no call selects" claim (fail closed), because the unresolved
   input may select the arm. Rejected: name the arm from the resolved calls
   and disclose the unresolved ones.
4. **Selected-arm credit.** Adopted: credit (`exposed`) as written above,
   because an input that provably selects the changed arm, paired with an
   exact oracle on that call's result, is the discriminator the change
   needs. Rejected: name the selection in the discriminate summary but keep the
   existing token rule for credit.
5. **Helper-lent literal inputs (#7981).** Adopted: a test-local check
   helper admitted under RIPR-SPEC-0197 rule 7 (#6482), whose assertion
   is `assert_eq!` with one operand exactly an owner call on a helper
   parameter, lends that parameter's literal argument to the owner call.
   When the literal at that position of a call to the helper provably
   selects the changed arm, the helper's exact assertion credits it
   (`check_color('S', "black")` with `assert_eq!(suit_color(suit), want)`).
   Only the scalar literals `loan_call_literals` reads are lent, and only
   when every argument of that helper call is one, so
   `check_color('S', want)` lends nothing; a variable, an expression or a
   call argument lends nothing. A char or byte literal argument is read
   whole (`','`, `b')'`, `'"'`): its contents never separate or close the
   call's arguments (#7990). This credits
   only: a helper call still blocks naming an arm as unselected
   (decision 3). A lending test that also names the owner must pass the
   direct path's identity gates (every mention a readable call, no owner
   result bound with `let`, no local shadow of the owner), as in
   decision 7. For a repo seam on a free function, full and compact grip
   also accept an admitted helper loan as positive activation evidence.
   The caller taking the owner as a function value withholds the loan. A
   helper that checks a neighboring arm leaves this arm unnamed (#16469).
   Rejected: keep helper arguments unresolved, which reads
   a helper-wrapped table of literal checks as unproven.
6. **Integer scrutinee arithmetic and value-equal respelling (#7989).**
   Adopted: a scrutinee written `param / N` or `param % N`, with `param` a
   primitive integer parameter (`u8`..`u128`, `usize`, `i8`..`i128`,
   `isize`) and `N` a positive integer literal, binds `param`. An integer
   literal input is evaluated as Rust does (truncating division, remainder
   with the dividend's sign), so `http_class(301)` reaches the `3` arm of
   `match status / 100`; any other input is not provable. A longer
   expression, another operator, a non-literal or zero divisor, or a
   non-integer parameter establishes nothing. Separately, a changed arm
   whose alternatives are all literals or literal-bounded integer ranges,
   each matching an alternative of the original by value and vice versa
   (`3` to `0x3`; `1..=3` to `1 | 2 | 3` still reads as changed), reads as an
   unchanged pattern, like reordered alternatives. Rejected: keep every
   computed scrutinee a non-goal, which leaves the common
   status-class and weekday matches unproven.
7. **Constant-row table inputs (#7989).** Adopted: an `assert_eq!` whose
   compared operand is exactly a direct owner call fed by a column of a
   constant-row `for` table (#5328, read by `constant_table_column`) is a
   selecting call when some row's cell selects the arm, since the loop
   runs the assertion once per row. Like decision 5 this credits only;
   table rows never name an arm as unselected. The assertion must be the
   test's own `assert_eq!` statement standing directly in the body of the
   `for` that binds the column, with no `continue`, `break`, `return` or
   `?` before it in that body and no block, closure or call around it; an
   assertion borrowed from a check helper never reads the test's table.
   As on the direct path, an assertion whose every compared operand names
   the owner never selects.
   The test must still pass
   the direct path's owner-identity gates: every owner mention a readable
   call, no owner result bound with `let`, and no local shadow of the
   owner. Rejected: keep loop bindings unresolved.
   One opening skip guard is read (cluster 12b, #6578): the loop body's first
   statement `if SKIPPED.contains(&key) { continue; }`, with no `else` and no
   label, where `key` is a name the loop pattern binds and `SKIPPED` is a
   `const` slice of plain string literals declared exactly once in the test
   file, with no attribute, named by no `use`, and with no glob import in the
   file (except `super::*` inside an inline `mod`) that could bring in another
   `SKIPPED`. The guard is read in its rustfmt spelling (`contains(&key)`);
   any other spacing leaves the table unread. The assertion then runs only
   for the rows the guard lets through, so a row whose key cell is listed
   never selects an arm, and an unlisted row keeps the same standing as in a
   loop without the guard. A key cell that is not a plain string literal
   (no escape, no raw form), any other early exit, and any other shape of
   guard leave the table unread, as before. Rejected: read every `continue`
   as skipping nothing, which credits the listed row the harness never runs
   (`mined-allowlisted-row-gopher`).

### Implementation Status

#5638 implements the Behavior above for a subset of the grammar. Everything
outside the subset reads as not provable, which never names an arm and never
credits one.

Implemented:

- integer, char, bool, and cooked or raw string literals, compared by value.
  A char-literal pattern (`'C' | 'S' =>`) reads since #7981; before it the
  arm-head reader masked char literals as comments and no char arm ever
  established. The standard escapes (`\n`, `\r`, `\t`, `\0`, `\\`, `\'`,
  `\"`, ASCII `\xNN`, `\u{...}` of one to six hex digits) decode to their
  scalar value (#7990); any other escape stays unknown;
- literal arguments a check helper lends to an owner call (decision 5,
  #7981), for credit only;
- `param / N` and `param % N` integer scrutinees and value-equal literal
  respellings (decision 6, #7989), which both select and name arms;
- constant-row table cells lent to the owner call, for credit only
  (decision 7, #7989);
- integer ranges with literal bounds (`a..=b`, `a..b`, `..=b`, `a..`),
  matched by value against an integer input (#5992);
- enum variant paths, qualified or bare imported, including `Some`, `None`,
  `Ok` and `Err`, when the payload is only `_`, `..` or bare bindings. A
  variant name with no lowercase letter (`Kind::A`, `Method::GET`) is read
  only as described below;
- or-patterns of these, and a top-level `_` or bare binding;
- first-match order: a guarded earlier arm blocks selection unless its
  pattern provably misses, and an earlier unguarded
  arm that provably matches means the input selects another arm;
- a changed pattern names the arm only when neither the original nor the
  changed pattern selects any observed input. It earns selection credit
  only from an input that moved: the input runs this arm under exactly one
  of the two patterns, the first later arm that provably takes it under
  the other is found with no guarded arm in between, and the two arms'
  results are provably unequal values (#5992). The original `match` is
  read as the current one with this arm's old pattern restored, so the
  credit says the test notices this line reverting. When the diff adds or
  removes more than one arm line in the owner, the other arms may not be
  the original ones, so the diff keeps the whole old line instead of a
  head cut (guarded arms excepted) and the moved input earns no credit.
  The credit needs the diff's old
  text to be a head cut anchored on this arm's unchanged body. A whole
  old line never earns it, even with an equal body, and an uncut old head
  arrives joined to the next line of the old file, so it never passes for
  a cut. It also needs
  the `match` to be the owner body's tail expression, so an arm's result
  is the return value. Results compare as literals of one kind, or as
  variants under the same qualifier by name, so `Kind::Alpha` and an
  imported `Alpha` never read as unequal. Only `Some`, `Ok` and `Err`
  compare by literal payload: another CamelCase path with arguments may be
  a function call (`Make(1)`) whose value need not keep its arguments.
  A pattern whose alternatives were only reordered (`"CA" | "MX"` to
  `"MX" | "CA"`) takes the same inputs and reads as unchanged.
  A changed arm's original is the adjacent removed arm with the same
  pattern, else the first adjacent removed line sharing a token. A
  qualified enum name is such a token for every arm of a multi-line hunk,
  so a token-paired original counts as read only when it shares an
  alternative with the changed pattern, or is a head cut anchored on this
  line's unchanged body (`1..=8 =>` for `1..=9 => "digit",`). A token-paired original that
  shares one may still be another arm of the hunk; the arm is then named
  against that arm's pattern;
- selection outranks tokens whenever the scrutinee is a direct owner input.
  A test that never names the owner (it reaches it only through a wrapper)
  passes no input to read, so its assertion tokens confirm as they did
  before selection (#6297, `match_arm_proximity_wrapper_confirms`). An
  owner imported under an alias in the test's file, or a file whose imports
  were not read, counts as naming it. A wrapper-only test whose expected
  side names a sibling variant therefore still confirms, as on main.

Not yet implemented (each reads as not provable):

- path-bounded ranges, tuple patterns against any scrutinee
  other than a tuple of distinct plain parameters, refutable payload
  subpatterns other than literal entries (#17419) and `@`;
- arguments resolved through an immutable `let` in the test;
- credit through a `let` binding of the call (RIPR-SPEC-0186 pairing).

The implementation adds these fail-closed conditions, which the Behavior
implies but does not spell out:

- a `self` receiver is a scrutinee like a parameter, when it cannot change
  before the `match` (a `mut self`, `&mut self`, `self: &mut Self` or
  `self: Pin<&mut Self>` receiver used anywhere else refuses);
- a free owner called through a path (`a::reason(..)`) is read only when
  the path starts with `crate`, `self`, `super`, `Self`, the owner's impl
  type, or the indexed root package or its lib target (a `pub use`
  re-export under that root is not resolved);
- selection credit requires the `match` to be the owner body's first
  unconditional expression, since a nested, short-circuited or
  early-returned match may never run;
- a test that may reach the owner through a helper (at any depth) or a
  non-standard macro (however its `!` is spaced) has an unresolved call;
- a test whose file imports a foreign same-named function, or whose package
  defines one, has an unresolved call;
- a qualified input whose type is neither `Self` nor the scrutinee's type
  is unresolved, as is one whose path above the type starts outside the
  workspace roots (`other_crate::RenameRule::LowerCase`). An owner name
  that is not unique in a complete workspace establishes nothing;
- a bare variant input (`LowerCase`) is unresolved when the test's file
  imports that name from a path whose type segment is not the scrutinee's
  type, renames an import to it, or glob-imports another type's variants
  (`use other::OtherRule::*`). A bare or type-qualified input
  (`RenameRule::LowerCase`) is also unresolved when the file imports its
  leading name from outside the workspace roots
  (`use other_crate::RenameRule;`). A module glob in a test file
  (`use other_crate::prelude::*`) is not read and stays a known gap;
- a qualified name with no lowercase letter (`Kind::A`, `Method::GET`) may
  be an associated constant, which a pattern compares by value. It reads as
  a variant, in the changed, earlier and later arms alike (#7670), only
  when its path is `Type::NAME`, with `Type` the
  scrutinee's type written unqualified (in the parameter's signature, or
  the impl header for `self`), or `Self` in that type's own impl. The
  owner's file must declare exactly one enum of that name listing `NAME`
  and no struct, union, trait or type alias of that name, import nothing by
  that name, glob-import no module (a `use super::*` inside an inline
  module, such as `mod tests`, brings in only that file's items)   and call
  no macro at file or module item level, nor any macro in statement
  position inside a function named like the owner (its expansion may
  declare a local `Kind` scoped to the match), and no function named like
  the owner may be nested in a block. The owner function, and any item in
  its body, may carry no attribute other than a compiler builtin (a derive
  only of the standard derivable traits, and no `cfg_attr`); an import that
  shadows a builtin attribute or derive makes that attribute unread (a glob of the enum's own variants
  cannot, so it does not). An
  unread proc-macro attribute or custom derive may declare a local `Kind`
  whose associated constant a pattern compares by value (#7692).
  A `#[test]` function without parameters is a test even when it is named
  like the owner (`fn sign()` for `Cmp::sign`), so its body's macros and
  attributes are not the owner's (#20458).
  Alternatively, the owner's file
  may bind that name through exactly one import, a top-level `use` without
  a rename, whose module path (`kinds::Kind` after `mod kinds;`,
  `crate::a::Kind`, `self::`, `super::`) follows recorded out-of-line `mod`
  declarations to exactly one workspace file, and that file must meet the
  same declaration rule. The owner's file must then declare no item of
  that name, call no such macro, and carry no such attribute on the owner
  function or an item in its body, glob-import no module inside an
  inline module (except `super::*`), and its recorded module chain must
  start at the workspace's `src/lib.rs` or `src/main.rs` or a
  `crates/<name>/src/` one. That root must be its package manifest's
  default target root (`autolib` and `autobins` on, no target moved by a
  `path` other than a `[[bin]]` naming `src/main.rs`). No workspace file
  may declare a `mod` of that file's stem (a package-root `lib.rs` with
  `mod src { mod lib; }`), use the `mod` keyword other than to start a
  plain `mod name;` or `mod name {` (macro input such as `mod $name;` or
  `m!(mod, lib)`), call or name `include!`, or carry a `#[path]`, which
  reaches anywhere; the sibling root (`src/main.rs` beside `src/lib.rs`)
  may not mention the stem at all, call an item macro, or carry an
  attribute other than a compiler builtin (a derive only of the standard
  derivable traits, and no `cfg_attr`), or import a glob or a name that
  may shadow a builtin attribute or derive, since an unread macro or proc macro there may declare
  the root a module; and no package file may sit outside
  `src/`, `tests/`, `benches/`, `examples/` and `build.rs`. Each path step
  must be the one `mod` of that name in its parent file, declared out of
  line at the file's top level, and its file may carry no inner
  `#![cfg]` or `#![cfg_attr]`. An inline or
  `cfg`-duplicated module on the path, a `cfg` or `cfg_attr` on the import
  or a module step, a chain below an inline module, a
  re-export, a rename, an `include!` or an unresolved module edge reads
  nothing. A
  test's uncased input is read
  only when no related test file outside the owner's file declares an item
  of that name, renames an import to it, or glob-imports a module other
  than `super`, a workspace root or the type's own variants, since a
  test-side `struct Kind` with `const A` makes `Kind::A` a constant.
  Otherwise, and for a bare uncased name (`A`), the pattern or input is not
  provable;
- a bare lowercase pattern (`target =>`) is a binding only when the owner's
  file declares no `const` or `static` of that name, imports no item by
  that name, and has no glob import of a module, since Rust compares a
  pattern that names a constant by value;
- a bare CamelCase pattern with no path and no payload (`Zero =>`) is a
  variant only when the owner's file declares no `const` or `static` of
  that name, imports no item by that name except from a CamelCase type
  (`use Kind::Zero`), renames no import to it, has no glob import of a
  module (a glob of a CamelCase type's variants does not count) and no
  item macro, since Rust resolves such a name to a constant first and
  compares it by value: with `const Zero: Option<u32> = Some(0);` the
  `Zero` arm takes `Some(0)`, so that input cannot rule it out (#18857).
  `None` is demoted only by an explicit declaration or import of that
  name. Otherwise the arm is not provable;
- the same holds on the input side (#19656): a bare CamelCase test input
  (`reason(Zero)`) is read as a variant only when it names one of the
  scrutinee's variants (a variant of the enum the owner's file declares for
  it, or `Some`/`None` and `Ok`/`Err` for an `Option`/`Result` scrutinee)
  and no `const` or `static` of that name sits in the test's file or the
  owner's file, which would shadow a glob-imported variant (a raw
  `const r#Zero` counts as `Zero`, #20056). Otherwise the
  input is not provable, so with `const Zero: Option<u32> = Some(0);` in the
  test file `reason(Zero)` neither rules out the `Some(_)` arm nor selects a
  later one. When the scrutinee's variants are not known (another enum the
  owner's file does not declare, or an alias such as `type Opt =
  Option<u32>`), a bare input keeps the earlier reading unless the test's
  file has a glob import of a module (`use common::*`, `use super::*`),
  which may bring in a constant of that name from another file. A name of
  a known variant is read as one only when the test's file imports it as a
  variant (`use demo::Kind::*`, `use demo::Kind::Beta`) or has no module
  glob other than `use super::*`: `use demo::consts::*` may bring `pub const
  Beta: Kind = Kind::Alpha` instead. A CamelCase path segment is read as a
  type unless the workspace index gives that name to a module (#20056):
  a `mod Consts` declaration, or a rename such as `use crate::other as Stuff`
  or `extern crate other as Stuff` (a renamed enum with a lowercase name stays
  an enum). That holds for a glob, for a named import,
  for the qualifier of an input (`ns::Kind::Beta`), and for an import in the
  owner's file that may make an arm's name a constant. The answer is by name
  alone: a workspace with both `enum Kind` and `mod Kind` reads neither as the
  enum here, which withholds credit from tests that do pass the variant. A
  module declared outside the indexed files is still read as a type. An
  explicit import of the variant wins over a glob of such a module;
- a payload-free pattern written as a path may name a constant too
  (`ns::Consts::Zed =>`, or an associated `Kind::Zed =>`), which Rust compares
  by value (#20056). It is not read as a variant when the scrutinee's enum is
  known and has no variant of that name, or when the segment before the name is
  a module: a name the workspace gives one, or any lowercase segment other than
  the scrutinee's type. The constant's value is not resolved, so an arm above
  the changed one that is written this way withholds credit from a test that
  does reach the changed arm. A module that re-exports the variants
  (`kinds::Alpha` with `pub use Kind::*`) loses credit the same way;
- the module `super` names can bind the input's name too (#19659). A test
  file whose file-root `use super::*` provably names a parent module reads that
  module's own `use` items and `const`/`static` items; a test module inline in
  any file reads the module enclosing the innermost module holding the glob. The parent is established only when the workspace index records every
  provenance edge of the test file as a resolved `mod` edge (`#[path]`
  included), and the scope that holds that `mod` declaration is the parent:
  when it sits inside an inline module (`pub mod outer { mod tests; }`), the
  inline module's own items are read, not the declaring file's root. A
  declaration inside an inline module records no provenance edge; then the
  parent is established only when exactly one indexed inline declaration's
  default (or `#[path]`) file layout names the test file. A declaration
  that no test build contains does not count while another one does: its
  `#[cfg]`, or the one on an inline module around it, is false whatever the
  platform and features are, as `#[cfg(any())]` and `#[cfg(not(test))]` are.
  A gate that `test` alone does not decide, such as `unix` or a feature,
  leaves the declaration counted, so parents that disagree stay ambiguous
  (#20074). That layout reads
  the `#[path]` literal and the module name from the parsed declaration
  (#20074): a doc comment mentioning `#[path = ".."]` is not a path
  attribute, `#[path = "tz.rs"] mod tests;` names `tz.rs` under the name
  `tests` (not the file stem), and `mod r#tests;` binds `tests`. A
  declaration whose name matches the file is preferred; a declaration
  of another name is read only when no own-name declaration names the
  file, and its `#[path]` is not resolved against the declaring file's
  parent. Raw-string `#[path]` literals (`r".."`, `r#".."#`) read their
  inner text. A declaring file directly under `src/bin/` is a binary crate
  root, so its inline modules resolve from `src/bin/` itself rather than from
  a directory named after the file, exactly as `lib.rs` and `main.rs` roots
  do; the stem-directory layout is still tried for the same file's module
  role. The same layout declared under more than one crate root (`lib.rs`,
  `main.rs` or a `src/bin/` root) establishes a single parent only when every root's parent scope chain binds the
  same names; differing scopes anywhere in the chain are ambiguous, and a
  bare input is not read as the variant through them (#20074). `super::super::*`
  climbs that many modules (a climb may stay in the same file), and a parent
  that itself globs `super::*` is read up the chain (at most four modules).
  When the parent is not established, the earlier reading stands. A known variant name is then not
  read as the variant when the parent declares a constant of that name, imports
  the name (explicitly, in a `{..}` list, `pub use`, or `as` the name) from
  anywhere but the scrutinee's enum, or globs a module (`use consts::*`)
  without also bringing the name in from the enum (`use Kind::*`,
  `use self::Kind::{Alpha, Beta}`). Imports from the enum keep the reading.
  A glob rooted at `std`, `core` or `alloc`, or of another type's variants,
  does not count, unless the parent itself rebinds that root (`mod std;`,
  `use other as alloc;`); `::std` always names the library. `r#Beta` binds
  the same name as `Beta`. A parent that defines a `macro_rules!` item
  and invokes that same macro at module level may generate such a binding
  (a `const` or a `use` the direct items do not show), so the name is not
  read as the variant there either; a macro that is only defined, or a
  different macro that is invoked instead, expands nothing of the defined
  macro and keeps the reading (#20056). The same holds for a parent that
  invokes a macro another workspace file defines (`crate::d!();`), when that
  macro's rules hold a `const`, `static` or `use`, accept an `item` or `tt`
  fragment, or invoke another macro that does. A rename of such a macro
  (`use crate::d as define;`) counts as the macro. The module-glob refusal is
  conservative:
  `use prelude::*` where `prelude` re-exports the variants, or a glob of a
  workspace module that brings nothing of that name, loses credit for a
  discriminating test. A known limit that keeps the
  earlier reading: a binding generated by a macro that no workspace file
  defines, whose expansion this reading does not see;
- an import counts as bringing the name in "as a variant" only when its
  enclosing module or block holds the test, so a `use demo::Kind::*` inside a
  sibling `mod m { .. }` does not exempt `use demo::consts::*` (#19659);
- only an `assert_eq!` operand confirms a selected arm: any `assert_ne!`
  form (`debug_assert_ne!`, `prop_assert_ne!`) passes for many arm results
  (`assert_ne!(reason(None), 2)` holds whether the arm yields 0 or 1);
- an `assert_eq!` whose every operand names the owner
  (`assert_eq!(reason(None), (reason(None)))`) never confirms, nor does
  any assertion in a test that binds an owner call's result with `let`,
  since that value may stand on the expected side and move with the arm.
  The module-glob rule for bindings above is broad: a `use super::*` in an
  inline test module of the owner's file demotes every binding arm there.

- A `match` whose value is consumed before the owner returns it (a method
  call on the closing brace, or `let x = match ..;` followed by anything but
  the bare `x`) can remap the arm's result, so no assertion confirms that
  arm (#12143). A bare `let`-then-return and a tail `match` do not remap.
- A diff that changes only the arm's one-line body, in a part the arm does
  not evaluate on every run (a branch of `A => if strict { 10 } else { 21 }`,
  a closure, a short-circuit operand, a skipping combinator), is read the
  same way (#17871): the input shows the arm ran, not that the changed part
  did, so no assertion confirms that arm. A body edit the arm always
  evaluates (`A => bonus + 11`) keeps its reading. Which branch a call takes
  is not evaluated, so a call that does take the changed branch is also left
  unconfirmed.
- The same holds when the changed part of the one-line body sits inside a
  value-collapsing step (`A => cap.min(10)` to `cap.min(11)`; the steps are
  those of RIPR-SPEC-0197, #17872): a small `cap` returns `cap` on both
  versions, so no assertion confirms that arm (#17871). The arm is not
  evaluated, so a call that does separate the versions is also left
  unconfirmed.
- A diff that rewrites the arm's whole one-line body keeps the arm's
  reading, except where the old body reappears whole in a part of the new
  body that the arm does not evaluate on every run (`A => 7` to
  `A => if strict { 7 } else { 21 }`, or to `fallback.unwrap_or(7)`)
  (#19182): a run through that part returns the old value on both versions,
  so no assertion confirms that arm. The old text is matched as a whole
  sub-expression, not by value, so `A => 7` to `A => if strict { 3 + 4 }
  else { 21 }` keeps its reading; that is a known limit.
- the read macros (`assert_eq!`, `println!`, `dbg!`, ...) are trusted by
  name, so the unselected arm is not named when the workspace defines,
  imports or may glob in another macro under a name that the owner, a
  function it reaches, a related test or a helper that test reaches
  invokes (#15022): a test-local `macro_rules! assert_eq` can run the owner
  with an input the call it wraps never shows. A name nothing on those
  paths invokes is not asked about. A glob of a workspace package does not
  count as foreign; a glob of any other crate does. In the repo seam view
  this refusal, unlike the others, does not keep the activation stage as it
  was (#15233): the inputs it read sit inside a macro whose expansion is not
  read, so the stage reads `unknown` (`activation_unknown`), never the
  generic `yes` that observed values alone would give. It is asked as soon
  as every visible input selects another arm, before the re-entry,
  unread-helper and outside-mention refusals, which keep the stage: a
  rebinding inside an inline test module also reads as a mention of the
  owner outside the related tests' calls, and would otherwise keep that
  `yes`. The summary names only the invoked read macros that are rebound.
  The scan ignores
  definition order, so a `macro_rules! assert_eq` defined after every
  assertion also refuses; that costs the arm its name, never credit.

## Required Evidence

- `fixtures/match_arm_blind` reads `weakly_exposed` with a missing
  discriminator whose `value` is `None`, on main and with RIPR-SPEC-0240
  applied (0240 does not touch `weakly_exposed`).
- A selected-arm control (`assert_eq!(reason(None), 0)`) reads `exposed`.
- An unresolved-input control reads no named missing discriminator and is
  not upgraded.
- A guarded-arm control reads no arm-selection missing discriminator. A
  guard-only edit carries only its guard's predicate finding, which may name
  the boundary under RIPR-SPEC-0186.
- The expected-side trap reads below `exposed`.
- Golden drift on the #5432 list is reviewed row by row: each finding that
  leaves `static_unknown` names its unselected arm, and none gains `exposed`
  without a selecting call and an exact oracle in one test.

## Non-Goals

- No guard evaluation.
- Except the bounded direct-record field input described below, no scrutinee
  that is not a direct owner parameter (fields, method results,
  computed tuples), except decision 6's single integer `/` or `%` by a
  literal and a tuple of two or more distinct plain parameters (#17419).
- No exhaustiveness checking beyond source-order first match.
- No change to RIPR-SPEC-0164 helper transfer, which keeps its own refusals.
- No new probe family, class, `static_limit_kind` or schema field.

## Acceptance Examples

Source for 1 to 3:
`fn reason(x: Option<i32>) -> i32 { match x { Some(v) => v + 1, None => 0 } }`,
the diff changes `None => 1` to `None => 0`.

1. Test `assert_eq!(reason(Some(5)), 6)`: `weakly_exposed`; missing
   discriminator `value` `None`, reason names arm `None =>` and observed
   `Some(5)`.
2. Test `assert_eq!(reason(None), 0)`: `exposed`.
3. Test `let x = make(); assert_eq!(reason(x), 6)`: no named missing
   discriminator; stays below `exposed`.
4. `match k { Kind::A => 1, _ => 2 }`, the diff changes `_ => 0` to `_ => 2`, test
   `assert_eq!(f(Kind::A), 1)`: `weakly_exposed`; missing discriminator
   `value` `_`.
5. `match x { Some(v) if v > 4 => 1, _ => 0 }`, the diff changes the guard
   from `v > 3`, test `assert_eq!(f(Some(5)), 1)`: no arm-selection missing
   discriminator. The guard-only edit carries only the predicate finding
   `v > 4`, which stays `weakly_exposed` and names `v == 4` as its boundary.
6. `match k { Kind::A => Kind::B, Kind::B => Kind::A }`, arm `Kind::B =>`
   changed, test `assert_eq!(f(Kind::A), Kind::B)`: `weakly_exposed`; missing
   discriminator `value` `Kind::B`.
7. `match n { 0 => "zero", 1..=9 => "digit", _ => "many" }`, arm
   `1..=9 =>` changed, tests `f(0)` and `f(42)` with exact assertions:
   `weakly_exposed`; missing discriminator `value` `1..=9`.
8. Same `match`, the diff changes the pattern `1..=8` to `1..=9`. Test
   `assert_eq!(f(5), "digit")`: not `exposed` (5 selects the arm under both
   patterns) and no missing discriminator is named. Naming the
   boundary input (`9`) as missing, as RIPR-SPEC-0186 does for predicates,
   is a follow-up.
   Test `assert_eq!(f(9), "digit")`: `exposed` (9 moved from `_` to the
   changed arm).
9. `match n { 0..=4 => 1 + 1, _ => 2 }`, the diff changes the pattern
   `0..=3` to `0..=4`. Test `assert_eq!(f(4), 2)`: not `exposed` (4 moved
   arms, but both arms return 2).

10. `fn parse_unit(raw: &str) -> Result<u32, E> { match raw { "" =>
    Err(E::Blank), "k" => Ok(1_000), _ => Err(E::Unknown) } }`, the diff
    changes the `_` arm's body. Test
    `assert_matches!(parse_unit("q"), Err(E::Unknown))` through a local
    macro whose first rule panics on a mismatch: `exposed`. The same test
    with input `"k"` or `""`, pattern `Err(_)`, the invocation after a
    `return;` or inside a closure, or a local macro that does not panic:
    not `exposed`.

## Test Mapping

- `crates/ripr/src/analysis/syntax/pattern_pin/tests.rs` and the
  `arm_selection.rs` pattern-pin unit tests (#6616): the verified macro,
  per-rule trust, delimiters, broad patterns, skipped invocations and
  rebindings. Verdict corpus cases `old-unit-assert-matches-macro` and
  `old-unit-assert-matches-sibling-arm` (negative control).

- `fixtures/match_arm_result_method_tail_not_credited`,
  `fixtures/match_arm_let_bound_returned_bare_credited` (#12143)
- `fixtures/match_arm_selected_untaken_inner_branch_control`,
  `fixtures/match_arm_selected_whole_body_edit_credited`,
  `fixtures/match_arm_selected_collapsing_body_step_control` (#17871)
- `fixtures/match_arm_selected_kept_value_branch_control` (#19182)
- `fixtures/match_arm_blind` (example 1, with the arm added rather than
  changed; the expected result is the same)
- `fixtures/match_arm_selected_credit` (example 2, with the arm added)
- `fixtures/match_arm_expected_side_trap` (example 6)
- `crates/ripr/src/analysis/classify/arm_selection.rs` unit tests: grammar
  elements, first-match order (examples 4 and 5), changed patterns, unread
  inputs, matches the call may skip, mutable typed receivers and foreign
  call paths.
- `crates/ripr/tests/match_arm_uncased_variant.rs`: examples 4 and 6 with
  single-letter variants; the enum imported from its module file or
  through `super::`; a struct with constants, a renamed import or a
  re-export in its place; and an owner item shadowing the import, a
  `cfg`-alternative inline module, a `cfg`-gated import beside a glob, a
  `crate::` path from below an inline module or from a module file named
  `src/main.rs` below inline modules or a package-root library, a
  nested module step beside a renamed import, a moved library root that
  declares `mod lib` through a macro (`mod $name;` or a passed `mod`
  token) or an included file, a module file compiled out by an inner
  `#![cfg]`, a sibling root whose unread macro, proc-macro attribute or
  custom derive may declare the owner a module, a statement macro in
  the owner, including one shadowing
  `assert!`, that may declare a local `Kind`, and a proc-macro attribute
  on the owner or a custom derive on an item in its body (#7692).
- `crates/ripr/tests/match_arm_unselected_identity.rs`: owner identity
  (foreign imports, a foreign call path, a shadowing closure, a two-level
  helper).
- `crates/ripr/src/analysis/test_grip_evidence/tests/unselected_arm.rs`:
  `a_rebound_read_macro_keeps_the_arm_unnamed` (#15022): a test-local
  `assert_eq!` that runs the owner with `Size::Medium` leaves that arm
  unnamed, while the same test with the standard macro names it;
  `a_rebound_read_macro_refusal_reads_activation_unknown_not_yes` (#15233):
  a rebinding defined after or before the assertions reads activation
  `unknown` and `activation_unknown`, never `yes` or `strongly_gripped`,
  while the standard macro reads `weak` with the arm named;
  `the_rebound_refusal_names_only_the_rebound_read_macro`: the refusal
  summary names a rebound `assert_eq!` and not a standard `println!`
  invoked beside it;
  `an_inline_test_module_rebinding_reads_activation_unknown`: the same
  rebinding inside the owner file's inline `mod tests` reads `unknown`.
  Honesty corpus case
  `rust_repo_exposure_rebound_read_macro_unselected_arm_not_promoted`,
  and the `Size::Medium` rows of
  `rust_repo_exposure_rebound_assert_eq_match_arms_not_promoted` and
  `rust_repo_exposure_late_assert_eq_definition_match_arms_keeps_credit`
  (a late definition never runs, yet the arm reads `activation_unknown`:
  the scan ignores order, and costs the arm its name, never credit).
- `crates/ripr/tests/match_arm_helper_selection.rs` (decision 5): a
  helper-lent char literal that selects the changed arm credits it; a
  literal for another arm and a variable argument do not; punctuation char
  and byte literals are read whole (#7990). Verdict corpus
  case `grid-match-helper`.
  A same-file `macro_rules!` that may define an item of the owner's name
  (#7985) makes the owner call ambiguous, so it credits nothing; a macro
  defining an unrelated name does not. A statement-position invocation of
  a macro defined outside the file that spells an item declaration of the
  owner's name (`emit!(fn suit_color(..) { .. });`) is ambiguous the same
  way; a call or bare mention there, and a std macro that expands to a
  literal (`stringify!`), are not (#8467). Unit tests: `crates/ripr/src/analysis/classify/macro_item_names/tests.rs` and the `crates/ripr/src/analysis/classify/helper_transfer/tests.rs` unit test
  `test_call_is_shadowed_by_a_macro_defined_same_named_fn`, plus the shared-gate
  test `macro_defined_same_name_is_a_foreign_rebind_for_every_gate_caller` in
  `crates/ripr/src/analysis/classify/reveal/tests.rs` (covering the owner-pin callers).
- `crates/ripr/tests/match_arm_table_selection.rs` and the
  `crates/ripr/src/analysis/classify/arm_selection/tests.rs` unit tests
  `integer_scrutinee_arithmetic_evaluates_the_input`,
  `a_value_equal_literal_respelling_reads_as_unchanged` and
  `a_constant_row_table_lends_its_cells_to_the_owner_call` (decisions 6
  and 7). Verdict corpus case `grid-match-table`.
- `crates/ripr/src/analysis/probes/diff.rs` unit tests: an arm-head edit
  drops the unchanged return value; a body edit, or a line with no other
  shape holding the edit, keeps it. Verdict corpus case
  `config-log-level-warn`.
- `crates/ripr/src/analysis/probes/diff.rs` unit tests: a respelled arm
  value drops the return value; a changed, suffixed, float or string value
  keeps it. Verdict corpus cases `mined-allowlist-listed-row-ftp` and
  `mined-allowlisted-row-gopher`.
- `crates/ripr/src/analysis/classify/arm_selection/tests.rs` unit tests for
  ranges and moved-input credit (examples 7 to 9):
  `integer_range_arms_select_by_value`,
  `an_input_that_moved_to_an_unequal_result_credits_a_changed_pattern`,
  `moved_input_credit_needs_provably_unequal_results`; and
  `crates/ripr/src/analysis/probes/diff/tests.rs`
  `an_uncut_old_arm_head_carries_its_old_body`.
- Verdict corpus cases `spec0229-unselected-range-arm` (example 7),
  `spec0229-range-widened-inside-input` and
  `spec0229-range-widened-moved-input` (example 8).
- Planned: a fixture for example 3 once `let` arguments are implemented.

- `crates/ripr/tests/macro_generated_tests.rs` (#6649): the always-called
  closure and nested `fn` credit, its refusals, the slice-pattern selection
  and the owner-scope macro control. Verdict corpus case
  `mined-macro-closure-header-length`.

## Implementation Mapping

- `crates/ripr/src/analysis/syntax/pattern_pin.rs` and
  `OwnerPinSyntax::exact_pattern_pin_value`: exact pattern pins through a
  verified local `assert_matches!`, parsed once per file per run.

- `crates/ripr/src/analysis/classify/arm_selection.rs`: pattern and input
  reading, scrutinee binding and first-match selection; integer scrutinee
  arithmetic and value-equal respelling (decision 6); helper loans and
  table rows (`with_helper_loans`, `with_table_rows`, decisions 5 and 7),
  fed from `crates/ripr/src/analysis/classifier/evidence.rs` and reading
  table columns through `analysis/syntax` `constant_table_column`.
- `crates/ripr/src/analysis/classify/activation.rs`: selection facts and the
  `match_arm` missing discriminator; keep constructors on observed values.
- `crates/ripr/src/analysis/classify/infection.rs`: an unselected arm reads
  weak infection.
- `crates/ripr/src/analysis/classifier/evidence.rs`: selector gating and the
  owner-identity defeats for a named arm.
- `crates/ripr/src/analysis/classify/reveal.rs`: selection confirmation and
  the selection-outranks-tokens gate.
- `crates/ripr/src/analysis/probes/diff.rs`: a changed arm pairs with the
  removed arm of the same pattern; a return value the edit left untouched
  is dropped when another shape on the line holds the edit.
- `crates/ripr-contract/src/domain/probe.rs` (`input_boundary_fact`) and
  `crates/ripr/src/output/related_test_miss.rs`: an examined test of a named
  arm misses an input (`missing_input`, "no test input selects arm"), not an
  exact assertion (RIPR-SPEC-0224).

## Metrics

- `match_arm_unselected_arm_named`: a `match_arm` finding whose resolved
  related calls all select other arms names the changed arm as missing.
- `match_arm_selected_arm_credit`: a resolved selecting call with a same-test
  exact oracle confirms the arm.
- Verdict-corpus false-actionable and false-silent counts on `match_arm`
  cases do not rise.

### Plain boolean assertion execution admission (#7788)

A MatchArm oracle spelled as an outer bare `assert!` must pass the existing
parser-backed assertion execution admission independently of token overlap.
A local macro with that spelling that merely evaluates its operand cannot lend
observation or a strong oracle. Assertions inside a skipped branch or an uncalled
closure are also refused. Direct standard assertions and supported eagerly called
local check helpers retain their credit. Admission filters assertion facts while
preserving the original test summary and assertion cardinality.

For a changed arm, an equality assertion contributes discriminator evidence
only when its bare macro name has no confirmed rebinding at that invocation
(#18471). A module-local replacement can discard the expected value and run a
different arm. Diff and repository analysis share the binding-site lookup.
An unaffected equality in the same test can still discriminate the changed arm.

The public API controls in `crates/ripr/tests/match_arm_assert_admission.rs` bind a
changed unknown-option parser arm to out-of-line tests. The adversarial fixture
`fixtures/match_arm_shadowed_assert` additionally pins this false-promotion in
the evidence-promotion honesty corpus. Qualified assertion macros, fallible
`ensure!`, dependency identity and helper-result propagation remain outside this
bounded change.

## Named field-selector boundary (#8479)

A plain parameter field in a statement-free tail match is outside the credited
whole-parameter selector rules. A candidate-current weak finding with reach
`yes`, discrimination `weak`, and a strong oracle in a directly calling test
may name `rust_field_match_selector_unresolved`. The whole match header and
unique direct-arm start lines qualify. Guarded, nested, computed, local or
ambiguous same-line shapes do not. This metadata preserves every class, proof
leg and missing discriminator; it proves neither Option identity nor that a
particular invocation feeds the assertion. Guidance first asks to inspect that
alignment and only then repair a demonstrated observation gap. Existing typed
limitations, including FFI/binding exposure, take precedence. Cached classified findings must be invalidated;
file facts and output wire versions do not change.

The preserved identities are finding/probe IDs; preserved counts are raw class
counts. Existing #5268 rules withhold the canonical repair-gap projection when a
typed limitation is present. MCP repair readiness and derived gate routes may
therefore refuse these rows as analyzer uncertainty. This is not exposure,
resolved test debt, or evidence that a consumer's strict qualification passed.
The supported direct-parameter genuine-gap case retains its canonical identity
and missing discriminator.

## Computed arm input (#15320)

A changed, unguarded arm whose scrutinee is computed inside the owner (a call
or method call in a tuple or other expression) is outside every selector rule:
ripr cannot match a test's input against it statically, so the finding stays
`weakly_exposed` whatever the tests assert. The limit is named only when the
scrutinee reads at least one owner parameter, `self` or local binding derived
from one, and the
arm's value reaches the owner's result: the arm body is `return ..`, or its
`match` is the owner's tail expression, the operand of a `return`, or bound by
`let NAME = match ..` where `NAME` is later the tail or a `return` operand. An
arm whose value only feeds something else (a log, a stored field) keeps its
ordinary gap, as does a scrutinee built only from literals and constants.
When a contributing related test calls the owner
directly with a `strong` oracle (`Finding::exact_owner_pin`) and the finding is
candidate-current with reach `yes`, discrimination `weak` and no input-boundary
discriminator, the producer names `rust_computed_arm_input`. The limit needs all five of: (1) the exact assertion is on the owner call's own result: an `assert_eq!`/`assert_ne!` operand is the owner call itself (`owner(..)`, `x.owner(..)`, `Self::owner(..)`, optionally behind `&` and followed only by `?`, `.unwrap()` or `.await`), not an assertion on state beside a direct call, a value derived from the call (`owner(..).len()`), the call wrapped in another call or beside an operator, or another assertion macro; (2) the arm is unguarded at head and its pattern (and any base-side guard) is unchanged apart from binding names (`(Ok(_), Ok(_))` -> `(Ok(x), Ok(y))`), or the arm is new and the diff removed no arm line in the owner; a narrowed or widened pattern (`Ok(0) | Err(_)` -> `Err(_)`), a changed literal, constructor or guard, an old arm that cannot be paired unambiguously (more than one removed arm line in the owner) and an unavailable base-side text keep the ordinary gap, because the discriminating input is then the one that no longer takes the arm; (3) the match input is computed inside the owner from a parameter, `self` or a local whose value derives from one through `let`, `for` or arm bindings (a local bound only from literals or constants is the same on every call; names are tracked for the whole owner, so a name that any site binds from a non-input, such as `for i in 0..3` beside `for i in items`, a shadowing `let x = 3;`, a `let` with no initializer or a closure parameter, is not an input anywhere in the owner); (4) the arm's value reaches the owner's result, and the arm produces one: an arm whose body holds `panic!`, `unreachable!`, `todo!`, `unimplemented!`, a call of `exit`/`abort`, `continue` or `break` anywhere keeps its ordinary gap, since an assertion on the owner's result cannot observe it, and so does a `match` inside a closure (a `|` in the head of an enclosing block, which also refuses a `match` nested in an or-pattern arm's block), whose `return` and tail are the closure's; and (5) the diff changes no line of the owner from its first line through the `match` head, because a changed match input or a changed binding before it changes what selects every arm. The limit does not establish that any test input takes the arm, including when an earlier arm changed in the same diff or when the scrutinee mixes an owner input with a value no test controls (a clock, the environment): the `stop=` text asks for one exact assertion whose inputs take the arm. A shorthand field in a struct pattern (`P { x, .. }`) names the field it reads, so renaming it is a pattern change, not a binding rename. It is set last, so
any other named limit wins. A parameter, field or local-name scrutinee, a
guarded or removed arm, an owner with no input, an arm another test input
positively leaves unselected, and an owner with no exact pin keep their
ordinary reading. Class, stages and `verify=` refusal are unchanged and the
canonical repair gap is withheld. The agent format prints a record (location,
id, the pinning test) and `stop=` naming the computed input; the human digest
says the exact assertion exists and the arm selection is unknown. Proof:
`crates/ripr/tests/computed_arm_input.rs`.

## Dereferenced and borrowed parameter scrutinees (#19663)

Two closed spellings of a parameter scrutinee are selected like a plain
`match k`, so the same input-ambiguity, constant (#19656) and first-match
checks apply and the variant-token fallback does not credit them:

```rust
pub fn f(k: &Kind) -> u32 { match *k { Kind::Beta => 7, .. } }   // `*p`, p: &T
pub fn g(k: Kind) -> u32 { match &k { Kind::Beta => 7, .. } }    // `&p`, p: T
```

- `match *p`: `p` is a non-`mut` parameter declared with exactly one `&`
  (`&T` or `&'a T`, never `&mut T`, `&&T`, `Box<T>` or a generic). A call
  input is read only when the argument is exactly `&<expr>` (one leading `&`,
  not `&mut`); `<expr>` is then read like a plain argument. Any other
  argument (a variable, `&&x`, a call, `&mut x`) is unreadable: it selects
  nothing and does not count as selecting another arm.
- `match p` with the same `p: &T` (#23228): an argument that is exactly
  `&<expr>` is read as `<expr>`, because a `match` sees through the borrow
  (`seats(&Plan::Pro)` runs the `Plan::Pro` arm). Any other argument is read
  as written, so `rate("us")` against `code: &str` keeps its reading.
- `match &p`: `p` is a by-value, non-`mut` parameter, and no arm pattern of
  the match contains `&` or `ref`, so the arms see `p`'s own variants.
  Arguments are read as for `match p`.
- The existing refusals (a guarded changed arm, a parameter that may be
  rebound or reassigned, a `mut` parameter, a result consumed after the
  match) apply unchanged. Method owners reading `*self` are unchanged.
- A tuple scrutinee may carry one deref or borrow component
  (`match (*k, n)`, `match (&k, n)`): that component reads under the same
  closed forms above (a shared-reference parameter and an argument that is
  exactly `&<expr>` for a deref; a by-value parameter whose arms do not see
  through the borrow for a borrow), and its input is judged without a
  scrutinee type, so only literal and prelude variant components select
  (unlike a plain component, which the typed-component reading below
  judges against its declared type). A second reference component, a
  projection behind one, or a name another component uses leaves the
  scrutinee unread.

A test that fed `f(&Beta)` with `const Beta: Kind = Kind::Alpha;` therefore
no longer reads `exposed` for a changed `Kind::Beta` arm, and a wildcard arm
is credited when an input provably reaches it. A discriminating call whose
argument is not exactly `&<expr>` (`f(&mut Kind::Beta)`, `f(&&Kind::Beta)`) or
whose input is not readable under the plain rules (`Kind::Beta.clone()`) now
reads `weakly_exposed`, the same as for a plain parameter.

## A body that gives one number on both versions (#21959)

Selecting the changed arm is not enough when its old and new body agree at the
tested input. `Some(a) => a * 2` (from `a + 2`) under
`assert_eq!(f(Some(2)), 4)` passes on both versions, so that call does not
select the arm for credit. Both one-line bodies are evaluated when they are
integer arithmetic (`+ - * / %` and parentheses) over literals, the names the
arm's pattern binds and the owner's parameters, and the call spells each of
those as a plain integer, with or without one `&`. A field, a call, a cast, a
constant, a float or a local is not evaluated, and the arm keeps its reading.

Two bodies that no input tells apart (`6` and `2 + 4`, `a * 2` and `a + a`) are
not a change in this sense: a test that pins the arm cannot do more, and keeps
its credit. They are compared at a few small and large numbers and around each
number they spell.

## Tuple scrutinee component types (#19663)

For a plain tuple scrutinee (`match (k, n)`), each component parameter's
declared type is recorded, and its enum variants are resolved from the
owner's file (or the one workspace file its import names) exactly as for
a plain scrutinee. An input component then also reads as a variant when
it is qualified by that component's type (`Kind::Beta`, or
`demo::Kind::Beta` from a workspace root) and names one of its variants,
or when it is a bare name that is a variant of that type, subject to the
same constant and import-ambiguity checks as a plain input (#19656): a
test-side `const Beta: Kind = Kind::Alpha;` is that constant, not the
variant, so `f(Beta, 0)` asserting the `Kind::Alpha` arm's value does
not credit a changed `(Kind::Beta, _)` arm. A discriminating call
(`f(Kind::Beta, 0)`, `f(Beta, 0)` under `use demo::Kind::*;`) keeps
`exposed`. A component whose parameter type is written qualified
(`remote::Kind`) records no type, as a plain scrutinee of that type
does, and a test file that may bind the component type's name itself
(its own `struct Kind` with an associated constant, or a glob import)
leaves a qualified or uncased input at that position unreadable, the
same rebinding distrust as for a plain input (#7620). Projected components (`a.1`), deref/borrow components
(`*k`, `&k`) and components whose type or variants are unknown keep
the untyped reading above.

## Direct record field inputs (#5500 / #5502)

The canonical match-arm selector also reads a bounded direct record input:

```rust
struct Lease { elapsed: Option<u128>, timeout: u64 }
fn charge(lease: &Lease) -> u64 {
    match lease.elapsed {
        Some(ms) => ms.div_ceil(1000) as u64,
        None => lease.timeout,
    }
}
// A direct argument supplies the selected field on this exact call.
assert_eq!(charge(&Lease { elapsed: Some(1001), timeout: 600 }), 2);
```

This is an extension of the existing parameter-to-arm and same-assertion
owners, not a second alias resolver. The match must remain a statement-free,
unguarded tail match on one named field of a plain immutable parameter. The
record must be a unique nongeneric root struct in the same indexed source file
as every related test; its selected field must have unambiguous prelude
`Option<u64>` or `Option<u128>` type. Namespace ambiguity, unknown item macros,
conditional fields, imported/aliased records and unread source refuse proof.
Critical raw identifier bindings retain their normalized identity for shadow
checks; raw references with unresolved provenance cannot borrow prelude names.
The current root owner's exact body must match the indexed source. Current and
original arm patterns must use unqualified prelude `Some`, `None` or `_` with
irrefutable payload bindings. A qualified constant named `None` cannot borrow
the standard variant's identity; unsupported patterns retain unresolved
selection rather than borrowing constructor spelling.
The direct shared-borrowed record literal must explicitly initialize its unique
selected field with `None` or `Some` of a literal. Other fields must also be
closed literals or constructors; spreads, shorthand, computations, mutable
borrows and a different record type refuse proof.

The existing selector consumes that initializer with its constructor intact.
Every relevant readable call selecting a sibling can name the missing arm;
an unresolved relevant call still prevents that claim. Existing assertion
admission and exact same-call/result pairing retain authority over exposure.
A selected call elsewhere in the test, or a selector-shaped value in another
field, the expected operand or diagnostics, cannot replace that pairing.

A local variable, helper-returned record and later field writes remain outside
this slice, including the current ub-review #1503 lease fixture. They require
constructor-preserving value/binding provenance from the existing authority;
this extension makes no claim that their observations or the consumer's strict
qualification have passed. The #8479 typed limitation continues to describe
those unsupported cases. Public wire schemas and gap policy do not change;
classified-cache generations must invalidate older semantic results.

The direct-record field slice also refuses unread statement macro expansions:
they can introduce caller-visible `Some`/`None` bindings without spelling those
names at the invocation. Existing macro-position and value-binding authority
admit only unshadowed trusted standard statement macros in this bounded path.
`fixtures/field_match_macro_option_shadow` pins a compiled counterexample whose
unchanged test passes even after the unobserved `None` arm is made wrong.

When supported direct record inputs all select sibling arms, the existing
missing-arm fact remains actionable. The legacy field-selector limitation must
not overwrite that established input boundary or withhold its repair identity.
Unsupported helper/mutable inputs still retain their limitation unchanged.

Direct-record same-invocation credit additionally requires the existing full
assertion execution admission. A parsed equality under `if false`, or another
unestablished execution path, is not an admitted oracle. This bounded producer
consumes the shared authority rather than adding a second path evaluator.
`fixtures/field_match_unexecuted_assertion` and the native API regression pin it.

## The value of a changed arm (#21357)

A one-line arm such as `"m" => Some(1000000),` gives two findings: the arm
(`match_arm`) and the value it returns (`return_value`, or `error_path` for an
`Err(..)`). The value is decided by evaluation, not by the arm's reading.

ripr evaluates the function for a test's literal input twice: as it is, and
with only the finding's line put back (the line it replaced, or no line). The
value reads `exposed` when an exact `assert_eq!` on that call takes the changed
arm, expects the new result, and the old result is known to differ.

The function as it was before the whole diff must also be in the closed form
and be known to return something else for that input. With two arms swapped,
putting one line back drops an arm that was there all along. ripr reads that
old function from the diff, so the line that names the function must be one the
diff keeps, and the return type must be the same. Otherwise the removed lines
may be another function's. A function the diff adds or moves gives no answer.
Nor does a diff that removes from the function's file a line that holds a `cfg`
test (`cfg(..)`, `cfg_attr(..)`, `cfg!`, `cfg_if!`, `cfg_select!`), `mod`, a
glob import, the function's name anywhere but in a call, or `assert_eq` without
its `!`: the test may have called another function or macro before.

Closed form. Outside it the value keeps its ordinary reading:

- A free function without type parameters or attribute macros, whose whole body
  is one `match` on a `&str`, integer, `char` or `bool` parameter, and which
  returns std's `Option` or `Result`. The arm stands alone on its line, a
  comment after it aside.
- Up to the arm that takes the input, every pattern is a literal, `|` of
  literals or `_`, with no guard and no attribute.
- The new value is built from literals (integer `+`, `-` and `*` included),
  `Some`, `None`, `Ok`, `Err`, and a string literal's `to_string()` or
  `to_owned()`. `into()` is not read: what it makes depends on the type.
- A `<<` is read when its result fits the narrowest integer of a return type
  that names only std types (`usize` counts as 32 bits, 128-bit types as 64);
  in an argument, or under any other type, when it is at most 127.
- The old value may be unread inside a different variant (`Err(format!(..))`
  against `Ok(2)`), unless evaluating it may leave the function.
- No indexed file spells a function, constant or `use .. as` with the name
  `Some`, `None`, `Ok` or `Err`, imports one of them with any other name than those
  on std's path to it, or spells a `macro_rules!` or `use .. as` with the name `format`.
  The same holds for the function's file as it was before the diff.
- The call names the function directly and reaches it under the RIPR-SPEC-0197
  free-call rule, and the assertion surely runs.
- No readable assertion of the function in the same test fails with the new
  code: `assert_eq!`, `assert_ne!`, or `assert!` of `is_some()`, `is_none()`,
  `is_ok()` or `is_err()`.
- The test is one of the related tests the report shows.
- A diff that removes lines in the function without pairing one with this arm
  gives no answer.

A glob import of a variant's name that a macro or an unindexed file declares is
not seen. ripr assumes that the rest of the test passes: a test that fails with
both versions for a reason not evaluated here can still be credited. So can a
test whose call reached another function before, when the diff changes that
import in another file, and a test of a line whose old text no longer builds.
Number types are taken at their std meaning and with rustc's overflow lints on:
a crate that redefines `u64`, or allows `overflowing_literals`, can read
differently.

## A changed `from_str` arm (#5334)

`assert_eq!("byte".parse::<Unit>().unwrap(), Unit::Byte)` pins the arm
`_ if s.eq_ignore_ascii_case("byte") => Ok(Self::Byte)` of
`impl FromStr for Unit`, but names neither `from_str` nor the arm. ripr evaluates
`from_str` for the test's string literal three times: as it is, with only the
finding's arm put back, and as it was before the whole diff. The arm's findings
(`match_arm`, `predicate`, `return_value`, `error_path`) read `exposed` when an
exact `assert_eq!` takes the changed arm, may hold with the first, and is known
to fail with the other two.

An `if` and its block, without any `else`, count as an arm, as in
`if s == "byte" { return Ok(Self::Byte); }`. Putting an arm back means the one line
it replaced, or no arm when the diff added every line of it. Any other edit of an
arm gives no answer, and neither does a line below the first of a new arm that holds
a statement or a choice beside its one value.

An arm may take several new texts (`"kilo" | "k"`, or two comparisons in a
guard). Its value needs one noticing test. The arm itself, a `match_arm` or
`predicate` finding, needs one for every string literal of its pattern and guard
that changes what the function returns, so an untested alternative stays visible.
A literal that `eq_ignore_ascii_case` takes is met in any case, and is asked for
when its lower, upper or capitalized form changes. A guard's literal is met by the
text that the test parses or that the `match` selects on, not by one that the guard
itself trims. An alternative that
is no literal, such as `s == ALT`, is not asked for, nor is every combination of an
`&&`.

Closed form. Outside it the finding keeps its ordinary reading:

- The owner is the `from_str` of the standard `FromStr` for a workspace type
  without parameters, found under the base-owner rule of RIPR-SPEC-0197 with its
  signature unchanged. The `impl` and its items are built as written.
- What decides the result is `match`, `if`, a guard, an early `return`, a `let`
  without `mut`, `==`, `!=`, `!`, `||`, `&&`, `|` and `&`, patterns that are string
  or `bool` literals, `()`, `_`, `|` or a lowercase name, and these methods of the
  text: `trim`, `trim_start`, `trim_end`, `to_lowercase`, `to_uppercase`, their
  `ascii` forms, `eq_ignore_ascii_case`, `starts_with`, `ends_with`, `contains`,
  `is_empty`, `as_str`, `as_ref`, `to_string`, `to_owned`, `clone` and `[..]`. A
  condition that needs anything else gives no answer, and neither does a trait of
  the workspace, or of a changed file before the diff, that has a method of one of
  the names called, or a macro that may declare one, whatever the trait is
  implemented for. A method that `str` has itself, called on the parameter or on its trimmed
  text, is not asked for, because no trait replaces it. A `const` or an `as` rename
  that gives the name of a pattern's binding, or a macro that may declare one, gives
  no answer either.
- The value is `Ok(..)` or `Err(..)`. A payload that is not a variant or
  constructor of the type over literals is unread: it equals and differs from
  nothing. An `Err` still differs from every `Ok`. A payload that runs a macro
  other than `format!`, such as `Err(anyhow!(..))`, gives no answer when it is reached.
- Two values of the type are told apart only when it derives `PartialEq`, and the
  diff does not add that derive or remove a written `PartialEq` in the file.
- The test parses with `"..".parse::<T>()`, `let v: T = "..".parse().unwrap()` or
  `T::from_str("..")`, on a string literal or the test's only binding of a name to
  one, and compares the `Result`, or the value behind `unwrap()`, `expect(..)` or
  `?`. `T` is followed to its declaration by the Names rule of
  RIPR-SPEC-0297. The same path is followed through the code before the
  diff, with the files under `tests/` and the modules that are `#[cfg(test)]` or
  called `tests` as they are now, and must end at the type that
  this `from_str` belonged to, or at a name that is certainly not there or private:
  such a test did not build before. A path that the Names rule cannot follow gives no
  answer. When a file moves, the old module reads its re-exports at the old
  path, undoing any edits made during the move (#22397). For example, if
  `facade/mod.rs` moves away and another file becomes `facade.rs`, the
  assertion may have parsed a different type before. A move between those
  two spellings of the same module preserves its name. An unreadable old
  source gives no answer for a path through it.
  `T::from_str` is not read when any other function of that name
  belongs to a type or a trait, or may come from a macro or an `include!`.
- The refusals of the section above for rebound `Some`, `Ok` and `Err`, for removed
  lines that may have bound the call, and for assertions that may not run hold
  here too. A test is not credited when another assertion that this rule reads fails now.

Recorded limits, which keep the reading they had: `is_ok()` and `matches!`, a
parse through a test helper or a table loop, `.ok()`, a type whose `mod` line the diff
changes, a variant that the diff renames while its text stays, a `Result` bound to a name and
unwrapped in the assertion, a test in another package, a run that did not read every
package of the workspace, a run that does not see the whole diff (`--path`, `--exclude`,
a binary, generated, symlink or submodule section, a deleted file of any kind), an arm whose fall-through before the
change parses a number, the body of an `else`, an `else if` that the diff adds, `if let`,
a changed scrutinee, a `from_str` that the diff adds, and an error value other
than a literal (`Err(ParseError::Empty)`), and a parsed type that only the other side
names (`assert_eq!(Unit::Byte, "byte".parse().unwrap())`). Not seen: a constant or
function in another file that the diff turns into a variant, a constant named by a
pattern that the diff removes from another file, a type name that another library
path in `Cargo.toml` gave to another type before, one that the diff gives to
another type through an import in a test module that is neither `#[cfg(test)]` nor
called `tests`, or through a re-export in an ungated module called `tests`,
a trait of a dependency that answers for text, a lowercase constant that a glob
import takes from a dependency, and an `==` that the diff changes in another file.
