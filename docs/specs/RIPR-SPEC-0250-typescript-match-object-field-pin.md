# RIPR-SPEC-0250: TypeScript match-object field pin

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
- #17553 (AVA `t.like` read as a relational check)
- #18986 (Vitest string and string-array comparisons)
- #17692 (AVA `t.like` credit requires the AVA runner and a plain receiver)

Linked PRs:

- #6686 (TypeScript verdict corpus)
- #7443 (RIPR-SPEC-0249)

Support-tier impact:

- No tier change. TypeScript stays Preview.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No schema version bump. No new oracle kind, strength, class, relation
  reason or limitation name.
- Adds `toMatchObject` to the RIPR-SPEC-0243 relational matcher row.
- Rust is not changed.

## Problem

The TypeScript verdict corpus reads `jest-mined-tomatchobject-field` as a
false gap:

```ts
// src/profile.ts
export function buildProfile(name: string, age: number) {
  return {
    name,
    adult: age >= 18,          // before
    adult: 18 <= age,          // after
    tags: [] as string[],
  };
}

// test/profile.test.ts
expect(buildProfile("ana", 17)).toMatchObject({ name: "ana", adult: false });
expect(buildProfile("bo", 18)).toMatchObject({ name: "bo", adult: true });
```

`toMatchObject` compares every field it lists exactly, as `toEqual` would,
and ignores the fields it leaves out. It lists `adult` at 17 and 18, so
every mutant of `18 <= age` fails it. ripr read `toMatchObject` as an
unrecognised matcher, so the finding was `weakly_exposed`. The same test
written with `toEqual` already read `exposed`.

## Behavior

**Matcher reading.** `expect(x).toMatchObject(o)` (and
`.resolves.toMatchObject(o)`) is a `relational_check` / weak oracle: on its
own it says nothing about the fields `o` leaves out. When `o` is a flat
object literal of scalar literals (`{ name: "ana", adult: false }`, the
shape RIPR-SPEC-0247 reads for mock payloads) the assertion records it as
its expected value. Amended 2026-10-15: on a direct
`expect(x).toMatchObject(o)` statement (not `.not`, `.resolves` or
`.rejects`), when `o` is a bare identifier naming a `const o = {...}` of
that flat shape, declared as a top-level statement of the same test or
callback body before the call, and the body names `o` only in that
binding and this one argument (and contains no `eval`, `with` or `\u`
escape), the assertion records the bound literal the same way. `.rejects.toMatchObject(o)` keeps its error-payload
reading (RIPR-SPEC-0243); one that reading cannot resolve stays `unknown`.

**Rule 1. A match-object pin reads exact for a returned field it lists.**
On a `field_construction` probe, a `toMatchObject(o)` assertion of an
oracle relation reads `exact_value` / strong, in the ladder, in its
related-test row and in the RIPR-SPEC-0098 observation guard, when all of
these hold:

- it observes the whole result of one owner call: `owner(...)`,
  `ns.owner(...)`, optionally awaited, or a local bound once to that call
  (not `f(owner(...))` or `owner(...).field`), and the test does not
  shadow the owner or, for `ns.owner(...)`, the namespace import `ns`
  (`const ns = fake()` in the body reaches the shadow, and a body
  `ns = await import(...)` counts only as one `const` the body uses
  solely as `ns.x`; amended 2026-10-15);
- the owner body has one `return` and no arrow or nested `function`;
- the changed line is `key: value` with `value` on that line (no `{`, `}`,
  `[` or `]` outside literals), found once in the owner;
- the literal that directly holds the changed line opens right after that
  `return` and closes with `}` followed by `;` or by a line that opens
  with `}`,
  so it is the whole returned value (`return { ... }.adult` fails);
- every top-level entry of that literal, the changed line's own included,
  is a plain `name: value`, shorthand `name` or method `name()`, and
  exactly one names `key`: the only entry on the changed line, which
  opens at the start of that line and ends on it (a quoted or computed key, a spread, an accessor
  or a second `key` entry fails);
- `o` lists `key` at its top level, and its string values are spelled
  with ASCII source text only (an object holding a non-ASCII string keeps
  the weak reading; an ASCII escape such as `"\u00e9"` is read; see Known
  limits).

Amended 2026-10-15 (#6654, identity helper): a pin on
`f(owner(...))` also observes the whole result of the owner call when `f`
is a test-local identity helper under the conditions RIPR-SPEC-0249
rule 1 lists in its 2026-10-15 amendment: a top-level, unexported
`function f(p) { return p; }` or `const f = (p) => p;` in the same test
file, with one plain identifier parameter, a body of exactly `return p;`,
a name used nowhere else in the file but as a direct call `f(`, and a call
whose one argument is the owner call itself. A helper that rebuilds or
transforms its argument (`return { ...p, adult: true }`) is not an
identity and keeps the weak reading.

Amended 2026-12-08 (#17553, AVA `t.like`): AVA's `t.like(actual,
selector)` compares every property the selector lists with `t.deepEqual`
semantics and ignores the rest, as `toMatchObject` does. In a test file that
imports `ava`, a `t.like(owner(...), o)` assertion is a match-object pin under
every rule 1 condition above (`actual` takes the place of the `expect(...)`
subject). A `t.like` in a file that does not import `ava` keeps the weak
reading: node-tap's `t.like` is an alias of `t.match`, which matches a string
field by substring, so it does not compare a listed field exactly.

Amended 2026-12-09 (#17692): the AVA `t.like` pin also needs the test to be
registered through AVA's own `test` import and `t` to be used only as
`t.method(...)`, the same two facts the AVA `t.throws` payload credit reads. A
type-only `import type { ExecutionContext } from "ava"` beside a `tap.test`
registration, or an AVA test that rebinds or passes `t` on, keeps the weak
reading when the registration is discovered. A callback with extra parameters,
a reference to `arguments` or `eval`, or a shadowed or escaped receiver also
keeps the weak reading. A regular callback can replace the matcher through
`arguments[0]`.

Amended 2026-12-10 (#17983, partial `toEqual`): a `toEqual` or
`toStrictEqual` whose expected argument is an object or array literal is not
an exact check of the whole value when the literal holds, at any depth, an
asymmetric matcher (`level: expect.any(Number)`, `expect.anything()`,
`expect.closeTo(..)`, `[expect.objectContaining(..)]`) or a spread of the
value under test (`{ ...got, name: "bo" }` beside `expect(got)`, or a spread
of a call of the same callee as the observed call). The matcher accepts a
family of values at that position, or compares the value with itself. Such
an assertion reads `relational_check` / weak, and an object literal is a
match-object pin under every rule 1 condition above for the top-level keys
it writes as a string, number, boolean or `null` literal (or a signed
number). A spread may carry any key, so only keys written after the last
spread count; a computed key may be any key, so it drops the keys written
before it; a key written again with another kind of value is not pinned.
An array literal pins no key. A spread of anything else
(`{ ...base, level: 80 }`) and a literal with no such part keep the
`exact_value` reading `toEqual` had.

**Listed field outside rule 1** (#17553). On a `field_construction` change,
a related pin (`toMatchObject`, or `t.like` in an AVA file) whose object lists
a key the changed line writes as an object-literal key (`{` or `,` before it,
`:` after it) with a value that differs from the removed line's value for that
key, but which rule 1 did not credit, names
`typescript_match_object_listed_field_unresolved`. A one-line
`return { len: n, kind: "s" };` is the common case. The pin may already
compare the changed field, so the finding keeps its weak reading and offers no
repair start instead of asking for an assertion the test may already make.

**Scalar expected value** (rule 4, #11256, #18986). Vitest compares a
string by value. For an array of strings it compares the length and each
position. A direct `expect(value).toMatchObject(expected)` with an
unshadowed `import { expect } from "vitest"` reads `exact_value` / strong
when `expected` is a string literal or a flat, dense array of string
literals, including `[]`. This includes literal `test.each` rows after
substitution. Positional rows of strings and string arrays may substitute
an array cell once as a direct argument in one assertion. If a callback
consists of `if (extra) { ... } else { ... }` on its optional last parameter,
a supplied array selects the first block and an omitted argument selects
the second. Each selected block must contain a single qualifying comparison.
The ordinary derived-property guard still applies. A file
that may register matchers or mentions `addEqualityTesters` receives no
new credit.

Jest rejects a primitive received value. Outside this Vitest case a
string, number, boolean or `null` literal (or a signed number) keeps
`unknown` / unknown and names `typescript_match_object_scalar_unresolved`.
The finding offers no repair start. Objects, other arrays, negation and
async modifiers retain their current readings.

**Getter key** (#13592, cause B4). A class getter that no test reads as
`recv.getter` is still run by `expect(recv).toMatchObject({ getter: <literal> })`
or `expect(recv).toHaveProperty("getter", <value>)`. The getter's relation
holds when `recv` is a constructed receiver that already passes the
identity, shadow and rebinding gates, the `expect(...)` subject is exactly
that name and is never written again in the test body, the receiver's
declaration is exactly `new Class(...)` with nothing after the call (no
ternary, `||`, `??`, member chain, `await`, parentheses or cast), the matcher is
chained directly on `expect(recv)` (no `.not`, `.resolves` or `.rejects`), and
the getter is a literal top-level key of a flat all-literal object (or the plain
identifier string of a two-argument `toHaveProperty` whose value is a scalar
literal). Computed or quoted-computed keys, spreads,
nested objects or dotted paths, non-literal values, asymmetric matchers, a
different subject and any spy, mock or member replacement naming the getter
earn no relation. The matcher call is found only in code: matcher text inside a
comment, a string or template literal, or the test-name string is not a call and
earns no relation. The row stays `relational_check` / weak, so the verdict is
at most `weakly_exposed`; rule 1 does not apply (the subject is not an owner
call result) and no repair start is offered.

### Decisions

The owner delegated these choices on 2026-10-04 ("make reasonable
documented decisions and proceed"). Recorded on #6654.

1. **Field-construction changes only.** Adopted: the pin compares exactly
   the fields it lists, so it discriminates a change to one of those fields
   of the returned object. Rejected: reading it strong on other seams,
   where an unlisted field or a value outside the object can carry the
   change.
2. **Weak, not unknown, by default.** Adopted: `toMatchObject` is a
   recognised matcher with known semantics, the same footing as
   `toHaveProperty`. Its default reading moves from `unknown` to
   `relational_check` / weak.
3. **Kind `exact_value`.** Adopted: the same reading `toEqual` gets on the
   whole object, limited to the listed field. No new oracle kind.
4. **One returned literal.** Adopted: an owner with several returns can
   reach the test through a literal the change does not touch. Rejected:
   reading which return a test input reaches.

### Known limits

- `typescript_oracle_confidence` reads the assertion's default (weak)
  strength, so a credited pin shows `low`.
- Expression-bodied arrows (`=> ({ ... })`), a literal assigned and then
  returned, shorthand fields (`adult,`), values that open a nested `{` or
  `[` literal or continue onto the next line (`adult: age >= 18` then
  `&& verified,`), and nested listed objects keep the weak reading.
- An expected object holding a non-ASCII string (`{ name: "José", adult:
  true }`) keeps the weak reading: the shared masker changes its byte
  length, so its keys are not read. The limit is on source spelling, not
  the decoded value: `"Jos\u00e9"` is read, and the pin still compares the
  decoded value exactly.
- A local bound once to the owner call is checked for test-own rewrites
  and escapes (#7497, landed): a member, bracket or non-null-bracket
  write, a bare rebinding, `++`/`--`, a compound assignment, `delete`,
  and an escape through any non-assertion call (`fix(bo)`,
  `this.fix(bo)`, `fix<Profile>(bo)`, a computed callee spelled
  `Object["assign"]`, or a parenthesized callee) withhold the
  whole-result credit for the local — for `toMatchObject` and for
  `toEqual` through the shared whole-result reader. Residuals: the scan
  is position-blind (a write anywhere in the body refuses the credit,
  including after the assertion — fail-closed, because hoisted
  declarations make textual order unsound); an aliased `expect` import
  stays withheld; a non-assertion call that shares an assertion matcher's
  name is still credited; bracket-spelled assertions (`assert["deepEqual"]`)
  are refused; destructuring-target writes (`[bo.x] = ...`) and
  `for (bo.x of ...)` rebinding are not modeled.

## Required Evidence

- On the TypeScript verdict corpus, `jest-mined-tomatchobject-field` moves
  from `gap` to `credited` and no other row moves. Amended 2026-10-15:
  `jest-spec0250-ex04-normalized-result` and
  `jest-spec0250-ex05-non-literal-expected` each move from `gap` to
  `credited` with their amendments.
- `cargo xtask goldens check` reports no drift.

## Non-Goals

- No reading of nested listed objects, arrays or asymmetric matchers
  (`expect.any`).
- No `toMatchObject` reading on predicate, error, side-effect or value
  seams.
- No change to Rust, Python or other languages.

## Acceptance Examples

1. The problem's change and tests: `exposed`; the related row reads
   `exact_value` / strong.
2. As example 1 with `const bo = buildProfile("bo", 18);
   expect(bo).toMatchObject({ adult: true });`: `exposed`.
3. As example 1 asserting `toMatchObject({ name: "bo" })` only: not
   `exposed`.
4. As example 1 with `expect(normalize(buildProfile(...)))` or
   `expect(buildProfile(...).meta)`: not `exposed`. Amended 2026-10-15:
   `expect(normalize(buildProfile(...)))` is `exposed` when `normalize`
   is a test-local identity helper
   (`function normalize<T>(value: T): T { return value; }`); a helper that
   rebuilds its argument, or a `let` binding of it, stays not
   `exposed`.
5. As example 1 with a non-literal argument (`toMatchObject(expected)`) or
   `.rejects.toMatchObject(...)`: not `exposed`. Amended 2026-10-15:
   `const grown = { name: "bo", adult: true };
   expect(buildProfile("bo", 18)).toMatchObject(grown);` is `exposed` when
   the body names `grown` nowhere else; a `let` binding, a second mention
   (`grown.adult = false`, `fix(grown)`), a nested or spread literal, an
   argument bound outside the test body, or a body with `eval`, `with` or
   a `\u` escape stays not `exposed`.
6. As example 1 with a second `return`, the field in a nested literal, a
   spread, a later `adult:`, `"adult":` or `["adult"]:` entry (on its
   own line, after another entry, or on the changed line), an accessor,
   `return { ... }.adult`, a changed `adult : 18 <= age` line that is
   the second arm of a multi-line `status: admin ?` ternary, or a changed
   `adult: age >= 18, senior: 18 <= age,` line where only `senior` changed:
   rule 1 reads no pin.

7. With a global `expect`, `expect(buildProfile("bo", 18)).toMatchObject("bo")`,
   or `5`, `true`, `null`: the row reads `unknown` / unknown, the finding
   lists `typescript_match_object_scalar_unresolved`, is not `exposed` and
   offers no repair start; `toMatchObject({ name: "bo" })` keeps its weak
   reading.

8. `const url = new Url(...)` with `expect(url).toMatchObject({ origin: "https://host" })`
   or `expect(url).toHaveProperty("origin", "https://host")` and a changed
   `get origin()` body: the finding reads `weakly_exposed` (not
   `no_static_path`, never `exposed`); a computed key, spread, nested key,
   dotted path, non-literal value, asymmetric matcher, `.not`, a plain-object
   subject or a shadowed receiver keeps `no_static_path`, and so does the
   same matcher text in a comment, a string or template literal, or the
   test-name string beside a real matcher that does not name the getter.

9. `expect(build("bo", 40)).toEqual({ name: "bo", adult: true, level: expect.any(Number) })`
   with a changed `level: age * 2,` line: `weakly_exposed`, the row reads
   `relational_check` / weak. With
   `toEqual({ name: expect.any(String), adult: true, level: 80 })` the same
   change reads `exposed`. `const got = build("bo", 40);
   expect(got).toEqual({ ...got, name: "bo" })` reads `weakly_exposed`, and
   `toEqual({ ...got, level: 80 })` reads `exposed`.

10. With `import { expect } from "vitest"`, `expect(shout("b")).toMatchObject("B!")`
    reads `exact_value` / strong. A changed return reads `exposed` for that
    assertion or a `test.each` row comparing the returned string or string array.
    An array of object subsets retains its relational reading.

## Test Mapping

- `crates/ripr/tests/typescript_vitest_match_object.rs` pins example 10 and
  checks the import, argument and comparison boundaries.
- `crates/ripr/tests/typescript_equal_partial_expected.rs` pins example 9;
  fixtures `typescript_equal_matcher_on_changed_field` and
  `typescript_equal_matcher_on_other_field_control` pin its first pair.

- `crates/ripr/src/analysis/language/typescript/tests/match_object_tests.rs`
  pins examples 1 to 6 and the owner-side conditions;
  `match_object_pin_looks_through_a_test_local_identity_helper` pins the
  amended example 4; `match_object_pin_reads_a_test_body_object_const`
  pins the amended example 5.
- `match_object_with_a_scalar_literal_reads_unknown_while_containers_keep_their_grade`
  and `match_object_scalar_names_its_own_limitation_and_withholds_the_packet`
  pin example 7 (rule 4); `match_object_scalar_limitation_withholds_the_start_with_its_own_wording`
  in `crates/ripr/src/output/typescript_packet_projection/tests.rs` pins its wording.
- `crates/ripr/src/analysis/language/typescript/tests/getter_matcher_key_tests.rs`
  (`literal_key_of_to_match_object_on_the_receiver_credits_the_getter`,
  `keys_that_do_not_name_the_getter_literally_earn_no_credit`,
  `a_key_of_a_different_object_earns_no_credit`,
  `a_shadowed_or_rebound_receiver_earns_no_credit`,
  `matcher_text_in_a_comment_or_string_earns_no_credit`,
  `a_non_ascii_comment_before_a_real_matcher_keeps_the_credit`) pin example 8;
  `a_getter_read_through_the_receiver_stays_exposed_beside_the_matcher_key`
  pins that a plain getter read keeps `exposed`.
- `fixtures/typescript-verdict-corpus` pins example 1:
  `jest-mined-tomatchobject-field` reads `credited`; the amended example
  4: `jest-spec0250-ex04-normalized-result` reads `credited`; the amended
  example 5: `jest-spec0250-ex05-non-literal-expected` reads `credited`.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/oracle.rs`:
  `oracle_for_matcher`, `expect_assertion_from_expression`.
- `crates/ripr/src/analysis/language/typescript/match_object_guard.rs`:
  `ts_owner_returned_field_key`, `ts_match_object_facts`.
- `crates/ripr/src/analysis/language/typescript/instance_class_guard.rs`:
  `PinFacts`, shared with RIPR-SPEC-0249.
- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `strongest_family_matching_oracle`, `project_credited_pin_rows`,
  `ts_changed_value_is_observed`.
- Amended 2026-10-15 (identity helper):
  `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `ts_observes_whole_owner_result_through_identity`, called by
  `ts_match_object_facts`; the helper list comes from
  `crates/ripr/src/analysis/language/typescript/tests_extract.rs`:
  `identity_helpers`.
- Amended 2026-10-15 (object const argument):
  `crates/ripr/src/analysis/language/typescript/match_object_guard.rs`:
  `match_object_consts`, `match_object_const_argument`; attached in
  `crates/ripr/src/analysis/language/typescript/oracle.rs`:
  `attach_match_object_const`; a read argument no longer lists
  `typescript_dynamic_assertion_unresolved` in
  `crates/ripr/src/analysis/language/typescript/static_limit.rs`.

- Amended 2026-11-08 (getter key):
  `crates/ripr/src/analysis/language/typescript/related_tests.rs`:
  `receiver_matcher_key_getter_read`, called from the getter branch of
  `receiver_owner_call_relation`.

- Amended 2026-12-10 (partial `toEqual`):
  `crates/ripr/src/analysis/language/typescript/equal_partial_expected.rs`:
  `partial_equal_expected`, called from `oracle.rs`; its keys are read by
  `ts_match_object_pin_assertion`.

## Metrics

- `typescript_match_object_pin_mismatch`: acceptance examples whose
  observed reading differs from this spec. Target: zero.
