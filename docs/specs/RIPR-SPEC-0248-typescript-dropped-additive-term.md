# RIPR-SPEC-0248: TypeScript dropped additive term

Status: proposed

Owner: product / analysis

Created: 2026-10-12

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #6654 (TypeScript corpus cases scored false after RIPR-SPEC-0243)
- #7418 (evaluate a same-module call term)
- #9515 (TypeScript grid false verdicts: property-test rows)
- #9437 (false-exposed TypeScript rows: rounding-function swap)
- #18872 (a non-zero term whose sum never reaches the returned value)
- #17784 (string concatenation read as a numeric term)

Linked PRs:

- #6686 (TypeScript verdict corpus)
- #7403 (RIPR-SPEC-0247)

Support-tier impact:

- No tier change. TypeScript stays Preview. The rule only withdraws
  `exposed` credit; it never adds credit.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No schema version bump. No new oracle kind, strength, class, relation
  reason or limitation name.
- Adds one post-ladder rule after RIPR-SPEC-0246 rule 1 and RIPR-SPEC-0243
  rule 8.
- Rust is not changed.

## Problem

After RIPR-SPEC-0247 the TypeScript verdict corpus has one false
`exposed` verdict, `ts-nodetest-quote-shipping-term`:

```ts
// src/pricing.ts
return { tier, totalCents: total + shippingFee(subtotalCents) };  // before
return { tier, totalCents: total };                                // after

// test/pricing.test.ts
assert.deepEqual(quote(6000, 100), { tier: "bronze", totalCents: 6000 });
```

`shippingFee` returns `0` at or above 5000 cents, so for the only tested
input the dropped term is `0` and the test passes on both versions. The
ladder credits the exact `deepEqual` without asking whether the change
can move the value the test compares.

## Behavior

**Rule 1. A change that only adds or drops one additive term needs a
tested input where the term is not zero.** On a value seam (a
`return_value`, `field_construction` or `predicate` probe), when the
changed line and its
removed counterpart differ by exactly one span, and that span is one
additive term (`a + t` against `a`, `a - t` against `a`, or `t + a`
against `a`, in either direction), an `exposed` ladder result keeps its
class only when some strong value assertion (`exact_value`,
`whole_object_equality` or `snapshot`; an error matcher such as
`rejects.toThrow` never sees the returned value) of an oracle relation
observes the whole result of an owner call (`owner(...)`, `ns.owner(...)`,
the `local(...)` of an `import { owner as local }` rename, optionally
awaited, or a local bound once to that call; not `owner(...).field` or
`f(owner(...))`; in `owner(owner(a, b), c)`, or a local bound to it, the outer
call's arguments) for
which `t` folds to a number of magnitude at least `1e-6`. A double sum
absorbs an addend below 2^-52 of its own magnitude (`6499 + 1e-13 ===
6499`), and a term of at least `1e-6` changes every sum below about
`4.5e9`. Otherwise the finding
reads `weakly_exposed`, discrimination `weak`, and its missing line names
the term and asks for an input that makes it non-zero. The discriminate
summary then says a change-specific rule withdrew the credit and repeats
that line, as it does after RIPR-SPEC-0246 rule 1.

The fold binds:

- an owner parameter to the call's argument at its position when the
  argument is a plain numeric literal (or a test-scope constant the
  RIPR-SPEC-0027 boundary path already resolves) and the owner body never
  rebinds the parameter: no assignment or compound assignment (with or
  without spaces, `fee=-0`, or through `p!`), increment, any `for (...)`
  header that mentions it, an assignment to any bracketed or parenthesized
  target holding it (`[p] = pair`, `[a, [p]] = x`, `({ a: { p } } = o)`,
  `(p as number) = 0`), shadowing declaration, and no `function` or arrow
  in the body;
- a constant-shaped name (`UPPER_CASE`) to the owner module's single
  immutable integer `const`.

Calls, members, strings and anything unbound fail the fold. When the term is
`callee(args)` and `callee` is a same-module function whose body is
`if (cmp) { return E; } return E;` or `return cmp ? E : E;`, the fold binds
`callee`'s parameters from the call arguments and folds the selected branch;
credit stays only on a non-zero fold (#7418). Other call shapes stay unwitnessed.

String amendment (#17784): when the term is one owner parameter the body
never rebinds, and an observed call passes that parameter a plain string
literal (single-quoted, double-quoted or a template with no interpolation;
no escape) whose content is not blank, holds no digit and is not a spelling
of `Infinity`, the term is witnessed and credit stays. `+` appends such a
string and `-` turns the result into `NaN`, so the two versions differ for
that call (`wrap('a', '*')` under `return ch + str + ch;` against
`return ch + str;`). An empty or blank string, a string arithmetic can read
as a number (`'0'`), and an argument that is not a literal stay
unwitnessed.

A term that
folds to `0` for every observed call reads "is 0 for every tested input";
a term some call leaves unfolded reads "is not shown to be non-zero".

The term is recognised only when dropping it leaves the rest of the
expression intact:

- the term holds identifiers, numbers, literals, calls, members and
  arithmetic only, balanced, with no `?`, `:`, `,`, `=`, comparison or
  logical operator at its top level;
- after a trailing term comes the end of the expression or an operator
  that binds no tighter than `+` (not `*`, `/`, `%`, `**`, `.` or a call);
- before a leading term comes `(`, `[`, `,`, `=`, `:`, `?`, `{`, a
  comparison or logical operator, a binary `+`, or `return`;
- a `- t` term has no top-level `+` or `-` of its own (`a - b + c` to `a`
  drops `-b + c`, not `-(b + c)`);
- the text before a trailing term ends in an operand, not a keyword such
  as `return` (`return +x` to `return` is not a dropped term), and
  compound assignment (`+=`) and `++` / `--` are never terms.

A term that names nothing (`+ 0`, `+ ''`, `+ 0x10`) is outside the rule:
it is the same for every input, so a non-zero literal always changes the
value and a zero literal is an equivalent edit this rule does not judge.

**Rule 2. A change that only swaps one rounding function for another
needs a tested input the two functions treat differently.** On the same
value seam, when the changed line and its removed counterpart differ only
in one `Math.round`, `Math.floor`, `Math.ceil` or `Math.trunc` name
replaced by another of the four, an `exposed` ladder result keeps its class
only when the swap's single operand folds, for some owner call of a related
test, to a value on which the two functions give different results
(JavaScript `Math.round` sends halves toward positive infinity, so `-1.5`
rounds to `-1`). The fold is the one rule 1 uses: owner parameters bind to
plain, optionally negated numeric literal arguments (or test-scope
constants) when the owner body never rebinds them. When every owner call of
every related test folds and none discriminates, the finding reads
`weakly_exposed`, discrimination `weak`, and its missing line says the
related tests only pass inputs whose pre-rounding value is whole (or rounds
the same way under both functions), so the rounding mode is not
discriminated. Anything the rule cannot read keeps the pre-rule credit
(fail open): a non-literal argument, an operand the fold does not support, a
related test whose owner calls it cannot enumerate (a local shadow, a helper
or hook that names the owner, an owner reference that is not a call), an
instance method owner, or no readable call at all. Static methods are read
through the class name the test imports (`Temperature.fromFahrenheit(212)`).
A test registered inside `for (const [a, b] of rows) { ... }` runs once per
row: when `rows` is a file-local `const` array of arrays of literals that
nothing else in the file references, and the pattern is a plain array
destructuring of identifiers, each owner call whose argument is a loop
variable folds once for every row (#9653). A computed row, a second
reference to the table, a nested or defaulted pattern or any other
statement outside the test keeps the pre-rule credit. A spread argument
(`owner(...xs, 4, 5)`) can supply any number of values, so the arguments
after it sit at unknown positions and are not bound to parameters; every
reader of an owner call's arguments (this rule, rule 1 and the other
position-binding guards) reads each position from the first spread on as
unreadable, neither a later argument nor an absent one (#9645).
The same rule reads a rounding call added or removed around an unchanged
operand (`return value;` to `return Math.trunc(value);`, or the reverse,
#17778): the side without the call is the operand's own value, so any
fractional fold discriminates and a whole fold does not. The missing line
says the change only wraps the operand in the call (or removes it).

### Decisions

The owner delegated these choices on 2026-10-04 ("make reasonable
documented decisions and proceed"). Recorded on #6654.

1. **Refuse unless witnessed.** Adopted: keep `exposed` only on a
   non-zero fold, as RIPR-SPEC-0027 keeps a boundary credit only on a
   witnessed boundary input. Rejected: refuse only when the term folds to
   zero, which leaves the corpus case (a call term) credited. Rejected:
   `static_unknown`, which needs a new static-limit kind across every
   renderer for one shape.
2. **Same-module call terms.** Adopted (#7418): a same-module `if`/ternary
   callee whose parameters bind from literal owner-call arguments can witness
   a non-zero dropped call term. Rejected: leaving every call term unwitnessed,
   which reads a discriminated call-term change as a gap.
3. **Literal terms excluded.** Adopted: a term with no identifier is out
   of scope. Five runner and oracle fixtures use `+ 0` / `+ ''` as a
   neutral edit; reading them as gaps would judge equivalence, which ripr
   does not claim.

Error, side-effect, call-deletion and match-arm seams are outside the
rule: their matchers (`toThrow`, `toHaveBeenCalledWith`, state reads) are
ones the fold cannot read, and demoting them would ask for a repair the
test may not need.

### Known limits

- A non-zero fold is necessary, not sufficient. Since #18872 a non-zero
  fold keeps the credit only where the changed sum is the value every call
  returns (see "Amendment 2026-12-10: the sum must reach the returned
  value"). The fold still does not ask whether a non-literal operand
  changes the result some other way.
- Method shorthand and accessors in an object or class literal inside
  the owner body (`{ add(fee) { ... } }`) are not read as nested
  functions, and a declarator scan stops at its first `=`, so a nested
  destructuring default (`const { a = 1, b: { fee } } = o`) is missed.
  Each can keep the pre-rule credit.
- The rebinding checks over-refuse: an indexed write keyed by the
  parameter (`rates[fee] = 1`) or a loop bound read from it
  (`for (let i = 0; i < fee; i++)`) unbinds it.
- Any arrow or nested function in the owner body makes every parameter
  unbound, so `items.reduce((s, x) => s + x, 0) + fee` reads
  `weakly_exposed` even with a non-zero `fee` argument.
- The rebinding check reads the owner body after the change. A diff that
  removes a reassignment on another line can let the fold bind the
  pre-change argument.
- A sum beyond about `4.5e9` can absorb a term between `1e-6` and 2^-52 of
  the sum; such a term still keeps the pre-rule credit. A term under
  `1e-6` reads as not shown to be non-zero even where the sum is small
  enough to show it.
- In `owner(owner(a, b), c)` only the outer call's arguments bind, so a
  non-zero term in the inner call (which still moves the outer result)
  does not witness the change.
- String terms never fold, and under string concatenation `0` is not an
  identity (`"n=" + 0` differs from `"n="`). Dropping `+ name` from
  `greeting + name` therefore reads `weakly_exposed` even when the test
  pins `"Hi Bob"`. That costs a false gap, never false credit.

## Amendment 2026-12-10: the sum must reach the returned value

The over-credit audit (#18849, #18872) found rule 1 crediting a non-zero
term that never moves the asserted value. `const unused = a + b;` becoming
`const unused = a + b + b;`, tested with `expect(wrap(1, 5)).toBe(6)`,
folds `b` to `5`, yet the returned `a + b` is unchanged and the test passes
on both versions.

A non-zero fold now keeps the credit only when all of these hold:

- The changed line is the whole expression the owner returns: a
  `return <expression>;` line (or the multi-line `return` rule 18 shares),
  the body of an expression-bodied arrow, or the lone `return` of a
  one-line owner `function f(a) { return <expression>; }`.
- That `return` runs for every call: nothing before it in the owner can
  branch or return early, and the owner is neither `async` nor a
  generator (`changed_return_runs_unconditionally`).
- The added or dropped span sits where nothing folds the sum away: every
  bracket around it is a grouping `( )`, an array element `[ ]` or an
  object property value `{ k: ... }` with no call, member, index or
  optional chain applied to it, and beside the sum at every level there is
  no operator that binds looser than `+` (comparison, logical, `??`,
  conditional, bitwise, assignment, arrow, comma, `in`, `instanceof`,
  `typeof`). Outer levels also may not scale the group with `*`, `/` or
  `%`. A span inside a string or template literal is never credited.

The same holds for a term witnessed by the string amendment (#17784): the
audit's string cases (`wrap('a', '*')` with the dead store, the untaken
branch and `(str + ch + ch).trim().slice(0, 1)`) are not credited.

Otherwise the finding reads `weakly_exposed` with the missing line "The
change to `wrap` only adds or drops the additive term `b`, which is not
shown to reach the asserted value: ...". The amendment only withdraws
credit.

Acceptance examples (tested with `wrap(1, 5)`):

- `const unused = a + b + b;` with `return a + b;` unchanged:
  `weakly_exposed` (fixture `javascript_dropped_term_dead_store_control`).
- `return a + b + b;` inside `if (a > 3) { ... }`: not credited. The
  unentered-guard reader reads it first as `reachable_unrevealed`, because
  no test call enters `a > 3`; this gate would otherwise leave it
  `weakly_exposed`.
- `return Math.sign(a + b + b);` and `(s + c + c).trim().slice(0, 1)`:
  `weakly_exposed`.
- `return a + b + b;`, `return 2 + (a + b + b);`,
  `return { v: a + b + b };` and the arrow `(a, b) => a + b + b`:
  `exposed`.

Known limits:

- A sum stored in a local and then returned unchanged
  (`const t = a + b + b; return t;`) reads `weakly_exposed`; the local is
  not followed to the `return`. That costs a missed credit, never a false
  one.
- A `return` after an early `if` that the tested call does not take, or
  inside a branch it does take, reads `weakly_exposed`: the path condition
  is not evaluated.
- `2 * (a + b + b)` reads `weakly_exposed` even though a non-zero factor
  keeps the change visible.

## Amendment 2026-10-22: rules 2 and 3

The TypeScript operator grid (#9502) found two `exposed` verdicts on
property-style tests, both from an exact matcher that cannot tell the changed
return value apart.

**Rule 2. An operator whose right operand is its identity in every tested
call is not pinned.** The rule applies on a `return_value` probe when the
identity input also hides the edit itself, which holds for three edits:
the operands of `*` rewritten in place (`return qty * unit;` against `return
unit * qty;`); the inverse operator over the same operands in the same order
(`a / b` against `a * b`); and an added factor (`return a;` against `return a
* b;`). Only `*` and `/` are read: `+` also concatenates strings, so neither its
operand order nor a zero operand shows that a test cannot tell the edit apart.
Any other edit, such as a changed operand or a dropped term, keeps the credit,
because the identity input can still pin it. The new line reads `return
<operand> <op>
<param>;`, with a plain identifier or number on the left and an owner
parameter on the right that the body never rebinds. An `exposed` result then
reads `weakly_exposed` when every owner call whose whole result a strong value
assertion observes passes `1` for that parameter. `return unit * qty` tested only through
`scaled(1, u)` against `u` returns the same number as `unit / qty`. One tested
call with another value, a nested owner call in the observed expression
(`scaled(1, scaled(3, 4))`), an argument the reader cannot read as a number, a
related test that does not call the owner directly, an owner call outside a
value assertion on its whole result (setup, a local, a weak matcher), or any
other assertion naming the owner keeps the credit. Only the right operand
counts: `1 / qty` differs from `qty`.

**Rule 3. An assertion built from owner calls alone cannot notice a changed
return value.** On a `return_value` or `field_construction` probe, an
`exposed` result reads `weakly_exposed` when at least one strong value
assertion observes the whole result of an owner call and compares it with
another whole owner call (`normalize(normalize(text))` against
`normalize(text)`), and every owner call of the related tests sits in such an
assertion: any other assertion naming the owner (a weak matcher included) or an
owner call in setup keeps the credit. A constant return value satisfies such a relation. An independent
expected value, a different function on the expected side, or a member read
of the result (`normalize(x).length`) keeps the credit.

The expected side may also be a local bound once by a single-line
`const once = normalize(t);` and named nowhere else in the test except inside
the observed call (`expect(normalize(once)).toEqual(once)`): the bound call
counts as the expected-side owner call. A `let`, a reassignment, a second
declaration, a type annotation, a multi-line initializer, an initializer that
is not a whole owner call, or any other mention of the local keeps the credit.

Both rules only move `exposed` to `weakly_exposed`; neither adds credit.

Known limits of rules 2 and 3:

- Rule 2 reads one operator between two operands. `a * b + c`, a call or
  member operand and a compound assignment keep the pre-rule credit.
- Rule 2 does not ask whether the identity makes the other mutants of the
  line equivalent; `%` and `-` still differ from `*` at `1`.
- A bare mention of the owner that the call counter cannot read
  (`.map(owner)`, `owner<T>(..)`, an alias binding, `other.owner(..)`) in a
  related test keeps the credit under both rules.
- Rule 3 reads the one-hop local only as a single-line `const`; a chain of
  locals (`const a = f(t); const b = f(a); ...`) or a destructured binding
  keeps the credit.

## Required Evidence

- The rule only moves `exposed` to `weakly_exposed`.
- Rule 2: on the TypeScript verdict corpus, `shape-static-factory-rounding`
  moves from `credited` to `gap` (#9437), `pw-loop-registered-rounding-mode`
  moves from `credited` to `gap` (#9653), and no other row moves.
- On the TypeScript verdict corpus, `ts-nodetest-quote-shipping-term`
  moves from `credited` to `gap` (false verdicts 10/101 to 9/101, false
  exposed 1/39 to 0/39), and no other row moves.
- `cargo xtask goldens check` reports no drift.

## Non-Goals

- Rule 1 does not read multiplicative identities (`* 1`, `/ 1`); rule 2
  owns the identity operand of the changed operator.
- No equivalence judgment for literal terms.
- No change to Rust, Python or other languages.

## Acceptance Examples

1. `return total + shippingFee(subtotal)` becomes `return total`; the
   only test asserts `quote(6000, 100)` exactly: `weakly_exposed`, missing
   line names `shippingFee(subtotal)` as not shown to be non-zero.
2. `return subtotal + fee + FLAT` drops `+ fee`; test
   `expect(price(6000, 5)).toBe(...)`: `exposed` (`fee` folds to 5).
3. As example 2 dropping `+ FLAT` where `export const FLAT = 499`:
   `exposed`.
4. As example 2 with the only test `price(6000, 0)`: `weakly_exposed`,
   "is 0 for every tested input".
5. As example 4 with a second assertion on `price(6000, 7)`: `exposed`.
6. As example 2 with `fee=fee-5;` on the line before the return:
   `weakly_exposed` (`fee` is rebound, so it is not bound); with
   `audit(fee);` there instead: `exposed`.
7. As example 4 with a second assertion
   `expect(Math.sign(price(6000, 7))).toBe(1)` or
   `await expect(price(0, 7)).rejects.toThrow("bad")`: `weakly_exposed`;
   neither assertion observes the returned value.
8. `return a + b + 0` against `return a + b`: the rule does not apply.
9. `return a + b * c` against `return a * c`, `return x - a + b` against
   `return x - b`, `total += fee` against `total`, and `return +x`
   against `return`: the rule does not apply.
10. `throw new RangeError("limit " + max)` against
    `throw new RangeError("limit ")` with `toThrow("limit ")`: the rule
    does not apply (error seam). The change is message-only under
    RIPR-SPEC-0243 rule 4, and `toThrow("limit ")` matches both `limit 5`
    and `limit `, so the finding reads `weakly_exposed` (it read `exposed`
    before the 2026-10-14 rule 4 amendment; corpus case
    `jest-spec0248-throw-message-term`).

11. `return qty * unit` becomes `return unit * qty`, and the only test is
    `for (u of 1..4) expect(scaled(1, u)).toBe(u)`: `weakly_exposed`
    (rule 2). Adding `expect(scaled(3, 7)).toBe(21)`: `exposed`.
12. As example 11 with `expect(scaled(4, 1)).toBe(4)` (the identity on the
    left operand): `exposed`.
13. `return text.trim()` becomes `return text.replace(/^\s+|\s+$/g, "")`, and
    the only test is `expect(normalize(normalize(t))).toEqual(normalize(t))`:
    `weakly_exposed` (rule 3). Adding
    `expect(normalize(" a ")).toBe("a")`: `exposed`.

## Test Mapping

- `crates/ripr/src/analysis/language/typescript/tests/rounding_mode_tests.rs`
  pins rule 2: whole inputs, a discriminating fractional input, fractional
  inputs both functions round alike, negative directions and unreadable
  calls.
- `crates/ripr/src/analysis/language/typescript/tests/dropped_term_tests.rs`
  pins examples 2 to 10, and example 1's message through the analogous
  `shipping(subtotal)` call term.
- `crates/ripr/src/analysis/language/typescript/tests/value_hiding_tests.rs`
  pins examples 11 to 13.
- `fixtures/typescript-verdict-corpus` pins example 1 itself:
  `ts-nodetest-quote-shipping-term` reads `gap`; `ts-grid-arithmetic-property`
  and `ts-grid-returns-property` pin rules 2 and 3.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/dropped_term_guard.rs`:
  `ts_dropped_additive_term`, `ts_parameter_is_stable`.
- `crates/ripr/src/analysis/language/typescript/dropped_term_reach.rs`:
  `ts_term_span_reaches_value`, `ts_one_line_returned_expression`; called
  from `ts_dropped_term_reaches_result` in `classifier.rs` (#18872).
- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `ts_apply_post_ladder_rules`, `ts_dropped_term_witness`.
- `crates/ripr/src/analysis/language/typescript/value_hiding_guard.rs`:
  `ts_neutral_operand_change`.
- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `ts_neutral_operand_hides`, `ts_assertions_only_relate_owner_calls`.
- `crates/ripr/src/analysis/language/typescript/oracle.rs`:
  `dynamic_argument_text` fills `TypeScriptAssertion::dynamic_expected_text`.
- `crates/ripr/src/analysis/language/typescript/rounding_mode_guard.rs`:
  `ts_rounding_swap`, `ts_rounding_witness` (rule 2).
- `crates/ripr/src/analysis/language/typescript/mock_payload_guard.rs`:
  `masked_owner_body`, shared with RIPR-SPEC-0247 rule 1.

## Metrics

- `typescript_dropped_term_mismatch`: acceptance examples whose observed
  reading differs from this spec. Target: zero.
