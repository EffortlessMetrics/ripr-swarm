# RIPR-SPEC-0243: TypeScript oracle and reach rules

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

- #1235 (TypeScript exposed observation guard, RIPR-SPEC-0098)
- #1239 (import-alias owner call, RIPR-SPEC-0102)
- #4103 (default-import and dynamic-import owner credit)
- #4554 (workspace package-name resolution)
- #6654 (corpus cases scored false actionable under the first draft)
- #7315 (literal rejection equality observes the rejected reason)
- #8714 (conditional-branch assertion guard and disclosure)
- #9138 (assertion after an always-exiting try/finally)
- #9150 (bare non-throwing exit first in a try block makes its catch unreachable)
- #8959 (lexically bound runner registrations)
- #9496 (chai throw forms, anchored `assert.match`, substring rejection
  regex)
- #9181 (CommonJS function export reached through `require()`)
- #9182 (`var`/`let` CommonJS runner bindings)
- #14241 (class exported as default by a later statement)
- #14088 (class imported by a named `require()`; re-declared `var` import)
- #15092 (class as a CommonJS module's whole export)
- #16252 (inline class expression as a CommonJS module's whole export)
- #16261 (class method overwritten by a later same-key member; rule 26)
- #16275 (class expression as a CommonJS named export; rule 27)
- #16353 (getter read straight off `new Class(...)`)
- #16306 (class method shadowed by a same-key field; rule 28)
- #16314 (class method replaced by an assignment; rule 29)
- #18939 (registration loops over literal tables read through their rows;
  rule 21b)
- #18873 (prototype method replaced by a module the test loads; rule 29)
- #22263 (static method replaced by a loaded module or a setup file; rule 29)
- #16349 (methods of an anonymous default-exported class; rule 19)
- #19460 (class prototype written by its own source file; rule 29. Static
  property or second export beside a class whole export; rule 19)
- #19486 (class prototype reached through an escaped prototype or class, a
  late alias, `__proto__` or `.constructor.prototype`; rule 29)
- #16365 (TypeScript `export = Name;` and `import x = require()`; rule 19)
- #16366 (a function beside a one-identifier CommonJS whole export; rule 19)
- #19166 (chai chains on Vitest's `expect`; recogniser order step 1)
- #16369 (a CommonJS export reaches the private helper it calls; rule 19)
- #20960 (a function attached to a top-level function is a node of the entry graph; rule 2)
- #17783 (an inline CommonJS function export is an entry; `let`/`var` values; rule 19)
- #17992 (an export name bound to another value is no relation to the same-named declaration; rule 19)
- #20649 (a `const`-bound function as the CommonJS whole export; rule 19)
- #20609 (a CommonJS `require` binding carries the cross-module caller chain; rule 2)
- #16370 (runner loaded with TypeScript `import x = require()`)
- #16431 (a `tape`, `ava` or `node:test` default bound under another name)
- #16436 (the same default bound under a suite spelling)
- #9435 (exact oracle ignored on five changed-line shapes)
- #9497 (skipped or unexercised tests credited as exposed; rules 17 and 18)
- #11196 (start rate: a conditional assertion in an unconsulted test no longer
  marks a finding's analysis incomplete; rule 11)
- #16969 (a dropped `&&` / `||` operand needs a tested input that it decides)
- #17137 (a value keyword shared by the changed value and an unrelated call
  argument is not a changed token)
- #13726 (a condition collapsed to `true` or `false` needs a tested input on
  its other side)
- #13750 (unresolved, alias and non-literal second bindings of a rule-5
  owner's module)

- #17417 (an added input-conditional alternative needs a tested input that
  activates it)
- #12459 (an exact test of an added string guard stays weak)

- #21732 (assertions of an awaited `waitFor` callback; rule 31)

Linked PRs:

- #6686 (TypeScript verdict corpus; mutation evidence for rule 10)
- #8712 (rule 2 implementation: negated Jest assertions earn capped credit)
- #8713 (rule 9 implementation: self-comparing exact matchers)


Support-tier impact:

- No tier change. TypeScript stays Preview. Rules 3 to 6 and rule 8
  weaken credit: a finding may move from `exposed` to `weakly_exposed`,
  `static_unknown` or `no_static_path`, and a reported strength may drop.
  Rule 7 adds credit only where an accepted spec promises it: it restores
  the `exposed` class RIPR-SPEC-0102 states for an alias-rename import.
  Rule 1 adds reach credit as an extension: it reads the awaited form of
  the `test` root that RIPR-SPEC-0027 lists. Neither RIPR-SPEC-0027 nor
  RIPR-SPEC-0085 names the `await` form, so rule 1 is recorded as intended
  drift. Rule 2 raises a negated Jest
  assertion from `unknown` to a weak or smoke strength, which matches the
  negated forms RIPR-SPEC-0027 (chai `.not`) and RIPR-SPEC-0085 (`t.not`)
  already state; no class moves from it, because only a strong oracle
  reaches `exposed`. Rule 10 adds credit from mutation evidence (#6686):
  a literal message check in chai `throw` or `node:assert`
  `throws`/`rejects` caught every mutant of its line, so the uncredited
  reading was a false actionable verdict.
  Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No schema version bump. No new oracle kind, strength, class, relation
  reason or limitation name. The TypeScript adapter starts emitting the
  existing `static_unknown` class under rule 8.
- Amends RIPR-SPEC-0027 (snapshot strength), RIPR-SPEC-0097 (base `Error`
  payload), RIPR-SPEC-0098 (guard scope) and RIPR-SPEC-0099 (workspace
  package names).

## Problem

The TypeScript preview adapter decides oracle kind, strength, reach and
class with its own chain in
`crates/ripr/src/analysis/language/typescript/`. Ten specs touch parts of
it. None states the whole chain, and two contradict the code: RIPR-SPEC-0027
calls snapshots weak where the code reads medium, and RIPR-SPEC-0098 says
value families are not guarded where the code guards ReturnValue and
FieldConstruction. Several links overstate or understate.

Measured with `ripr check --format json` on one-function git fixtures
(`src/lib.ts` holds `price(amount)`; the diff changes `return amount - 10`
to `return amount - 20`; the test imports `price` from `../src/lib`). The
binary was built from d52f0eff, whose TypeScript source differs from main
bcb0be576 only by two `miss: None` field additions. The scenario scripts
were not committed; each row below states its input.

| Test snippet | Today | What it pins |
| --- | --- | --- |
| `expect(price(150)).not.toBe(150)` | `relational_check` / weak, `weakly_exposed` (rule 2, #8712; before: `unknown` / unknown plus `typescript_oracle_helper_gated` naming `expect(...)`) | that the result is not 150 |
| file-local `const expect = (x) => ({ toBe() {} })`, then `expect(price(150)).toBe(999)` | `exact_value` / strong, `exposed` | nothing |
| chai-imported `expect(price(150)).toBe(140)` | `exact_value` / strong, `exposed` | nothing: chai has no `toBe` |
| `toThrow(Error)` after `"empty"` changed to `"blank"` | `exact_error_variant` / strong, `exposed` | any thrown `Error` |
| `import price from "../src/lib"` with no default export | `direct_owner_call`, `exposed` | nothing: the binding is not `price` |
| owner `add`; `add(1, 2); expect(address).toBe("x")` | `exposed` | `address`, not the result of `add` |
| `import { price as p }`; `expect(p(150)).toBe(140)` | `weakly_exposed`, `propagation_unknown` limitation | the changed result |
| node:test ESM `await test("price", () => { assert.equal(price(150), 140) })` | `no_static_path`, no disclosure | the changed result |
| `jest.mock("../src/other")` plus `toBe` | `exposed`, `gap_state: static_limitation`, plus `typescript_mock_only_observer` ("observed behavior is opaque") | the changed result |
| `src/lib.ts` returns `fee(amount - 10)` with `fee` imported from `./other`; the test has `jest.mock("../src/other", () => ({ fee: () => 5 }))` and `expect(price(150)).toBe(5)` | `exposed`, `mocked_module` (measured in review) | nothing: the mock swallows the changed value |
| `expect(price(150)).toMatchSnapshot()` | `snapshot` / medium, `weakly_exposed` | an unseen stored value |
| ReturnValue change, only `expect(() => price(150)).toThrow("bad")` | class `weakly_exposed`, finding oracle `exact_error_variant` / strong | a throw the change does not touch |

The rows that read `exposed` while pinning nothing are false exposure. The
alias row and the `await test` row are false downgrades of a real
discriminator. The unrelated-mock row is a correct class with a
contradicting limitation. The rest is either correct but unstated
(snapshot) or a display mismatch filed separately.

## Behavior

A change that adds a case to a rule below, or narrows one, goes in an addendum
file under `RIPR-SPEC-0243.d/` (see `docs/SPEC_FORMAT.md`, Addenda), not in this
file. Addenda are normative and are read together with this spec. A change
that replaces a rule, and every acceptance example, still edits this file.

Paths are relative to `crates/ripr/src/analysis/language/typescript/`.
Paragraphs headed Rule 1 to Rule 22 mark behavior changes. Rules 1 to 8
are numbered in reading order; rules 9 to 11 were added later. Every other statement below is current behavior and is
normative.

### Verdict ladder

For #12951, a whole-file single-line replacement of one decimal safe-integer
return in a straight-line switch can keep the weak-oracle verdict when one
related direct Vitest test selects that unique literal-string case and its
direct `toBeLessThan` assertion passes for both values. The function module,
switch arms, imports, test registration, call and assertion must satisfy the
bounded AST witness; a changed case label, a competing related test, a
shadowed binding, a failing or distinguishing threshold, or an unresolved
selector keeps the existing conservative verdict. This exception does not
populate a positive infection stage: the generic TypeScript preview infection
stage remains unknown. Repair readiness remains subject to the shared packet
validator and the available package and runner evidence.

For #18074, the owner's module need not be exactly the owner. It must hold the
owner as its one exported function, and every other top-level statement must be
an inert declaration: an import, or a function, class, variable, type alias or
interface declaration, optionally exported. Comments are allowed. A sibling
whose text names the owner or `eval`, a statement that runs at load, a
re-export list, a default export or an overload signature keeps the
conservative verdict, because only this module can rebind the owner.

`classifier.rs` decides the class in this order; the first match wins:

1. no related test: `no_static_path`; reach, observe and discriminate are
   No. The missing text names an unresolved alias when one blocked the
   import, otherwise it says no test references the owner.
2. no related test with an oracle-eligible relation (only heuristic
   relations): `weakly_exposed`, all stages Weak.
3. every oracle-eligible relation is `ModuleEntryCall`: `weakly_exposed`.
4. the family-matched strength is Strong, the predicate boundary is
   witnessed (Predicate family only), and the observation guard passes:
   `exposed`, or `static_unknown` when rule 8 applies.
5. Strong, but the boundary or the guard failed: `weakly_exposed` with the
   boundary limitation or the `propagation_unknown` observation limitation.
6. otherwise `weakly_exposed` with a weak-oracle summary for the kind.

These ladder steps alone leave infection and propagation unknown. The
later rules can also report `reachable_unrevealed` or `infection_unknown`.
A related test with no assertion remains `weakly_exposed` under the ladder.

### Directly asserted comparisons (#11034)

For an already `exposed` predicate, the adapter can record infection and
propagation as `yes` together. The change must replace a single line. On
each side, the only statement in a synchronous exported function returns
a relational comparison between its sole plain parameter and a decimal
safe integer. The function is the only declaration in the module.

The test module imports the owner directly by its name from a relative
path inside the workspace. An explicit extension must name the edited
file. An extensionless path needs an unambiguous file without competing
modules. The test imports `expect` and `it` or `test` from Vitest. Its sole
registration runs a synchronous arrow with one assertion such as
`expect(price(10)).toBe(true)`. The boundary input must belong to this
exact call and the two comparisons must give different boolean results.
The assertion can pin either result. The adapter records both results,
the expected value, the call and the assertion location. This is a static
calculation. It makes no claim that a runner executed the test.

A bundler or runner alias can load another module for the written
specifier, for example `resolve.alias` in `vitest.config.ts` pointing
`../src/owner` at a stub. When any workspace config that the reach-gap
disclosure treats as able to remap imports applies to the test file, the
adapter records neither stage (Devin review of #19348).

A missing binding, a setup call, an intervening expression or a separate
unasserted call supplies no such evidence. This reader considers at most
16 related tests and reads at most 64 KiB per source. Existing stage
limitations take precedence. Classification, confidence and eligibility
for a repair packet remain unchanged.

### Test registration

- A test file is a routed TS/JS source whose stem is `test` or starts
  with `test-`, or ends in `.test`, `-test`, `_test`, `.spec` or `.cy`; or
  that sits under a `test`, `tests` or `__tests__` directory; or that
  matches `spec/**/*[sS]pec.*`. `src/x.e2e-spec.ts` is not a test file.
  A file with a parse error yields no tests.
- Test roots are `test`, `it` and `specify`; describe roots are
  `describe`, `context` and `suite`, with the modifiers and inactive forms
  RIPR-SPEC-0027 lists.
- A registration is an expression statement whose expression is the root
  call. `const x = test(...)` registers nothing.

**Rule 14. Registration provenance and unused function values (#8959).**
Bare and awaited registrations use the same runner-binding admission. A
local no-op, unrelated import or shadow cannot donate its callback's tests.
A top-level immutable result of a named Vitest/Playwright `test` import's
`.extend(...)` retains registration provenance when the imported receiver
has no other uses that could replace or expose its mutable extension method.
Arbitrary factory results and mutable bindings are not treated as runners.

Method signatures in interfaces and type literals are erased (#19312).
Their names supply neither execution nor observation evidence. For example,
`expect(0 as unknown as { f(n: number): number }).toBe(0)` cannot observe
the result of a separate `f(1)`. The same applies to the initializer of a
local used as the received value. A parameter in such a signature cannot
pass a test local to a function. An actual call, write or escape still
counts, even when its type annotation contains a method signature.

A plain `const` function value with no reference outside its declaration
does not execute its body. Relation discovery masks that initializer in a
separate reach view, including heuristic fallbacks and supported named
callback bodies, while retaining the original source for evidence. Opaque
`eval`, `with` and escaped identifiers
prevent this unused-value proof. Byte-preserving masking keeps Unicode
source offsets aligned with parser spans. If the owner call is only in that
unused closure, no test path is established. If the owner executes outside
the closure but only its assertion is dead, the existing `weakly_exposed`
with unknown oracle remains correct. Supported executed callbacks retain
RIPR-SPEC-0246 semantics; this is not a general invocation graph.

A recognized synchronous `expect` value matcher can inspect an inline
function without invoking it (#19280). Mask that argument, including its
parameter defaults, in the reach view. A check on that function object
cannot observe a separate executed call. This applies to `toBe`,
`toHaveLength`, smoke checks, literal `toEqual` and `toStrictEqual`, and
checks against the built-in `Function` constructor with `toBeInstanceOf`
or `expect.any`. The same holds under `.not`. Throw matchers, promise
modifiers, files that may register matchers, immediately invoked functions
and other passed or aliased functions keep their existing rules.

The complementary `jest-mined-local-noop-describe` and
`jest-mined-local-noop-test` corpus cases are incorporated from #8968,
commit `5d7657fbc7240b2c0a62c9934ca2e7fda3a1b209` (Claude). Their original
Jest runtime-mutant labels and source hashes are retained with attribution;
copying those labels does not claim an independent runtime rerun.

**Rule 13. A called suite factory is its expansion (2026-10-20).** A
top-level `function factory(a, b) { describe(a, () => { ... b(x) ... }); }`
registers nothing until it is called, and its assertions name the owner only
through a parameter. Each top-level call `factory("sum", sumAll);` reads as
the factory's statements with every parameter replaced by its argument, as if
written out at that point (the line reported is the call's). It expands only
when all of the following conditions hold:

- the factory is a non-async, non-generator declaration whose parameters are
  distinct plain names (no default, rest or destructuring) and whose body is
  only call statements (registrations and hooks), with no declaration,
  `return` or control flow;
- the file mentions the factory only at its declaration and at top-level
  expression-statement calls; a reassignment, export, alias, method call
  (`.call`, `.bind`), nested call or second declaration leaves every call
  unexpanded, while a call with other than exactly one plain argument per
  parameter (spread, type arguments, awaited) is skipped on its own;
- each argument is a string or number literal or a plain identifier. A
  parameter bound to an identifier is used in the body only as a callee
  (`impl(...)`); one bound to a literal only as a whole call argument
  (`describe(name, ...)`), not inside a template or as a member;
- the body does not rebind a parameter and does not already mention an
  identifier argument, so the renaming captures nothing;
- no parameter is spelled inside a string, template or comment of the body,
  and the body has no bare `/` (a regex or division), so the renaming never
  changes an expected value or a title;
- the file contains no `\u` escape outside a string, template or regex
  literal (inside one it spells no name; a comment is not told apart and
  still stops expansion), and at most eight calls expand per file.

A top-level call with an inline arrow callback also expands when its same-file
wrapper invokes that callback exactly once with a named runner import
(`it`/`test`, including renamed imports), or with a local helper that forwards
the title and supplied test body to that import. An optional enclosing
`describe` must be a named import from the same runner and must pass the suite
title through unchanged. The supplied callback must contain only direct
registrations through its parameter, with literal titles and inline bodies.
An adapter that instead calls the supplied body with a plain object of
functions from inside the runner callback supplies reach only: no assertion in
that body is credited, and its assertion admission is unresolved.

One guard is decided instead of refused (#10439, unjs/pathe
`test/glob.spec.ts`). A helper declared inside the wrapper's suite callback may
open with `if (/a|b/.test(label)) { RUNNER.skip(label, () => {}); return; }`
when the regex has no flag, every alternative is made of letters, digits,
`_`, `-` and spaces only, `label` is the helper's title parameter and `RUNNER`
is the import the helper forwards to. A title then matches exactly when it
contains one of the alternatives, so each registration is decided from its
literal title: a matching one expands to `RUNNER.skip(title, () => {})`, any
other as without the guard. Between that helper and the call that hands it
over, the suite callback may hold
`helper.skip = (label, body) => RUNNER.skip(label, () => {});`; a registration
written `it.skip(title, body)` through the callback parameter then expands to
a skipped registration as well. A skipped registration reaches nothing.

The guard trusts the regex built-in, so it is decided only when loading the
file runs nothing else before the registrations: every top-level statement is
an import, a type alias or interface, a function declaration, a `const`,
`let` or `var` of plain names each left without an initializer or bound to a
function or a string, number, boolean or `null` literal, or a call of the
wrapper, and every one of those calls expands. Any
other statement (an assignment, another call, a class, a block, an export)
stops the expansion as any other guard does.

Any other guard, substituted or dropped bodies, rebinding, unresolved
forwarding and cross-file wrappers do not expand. Unindexed runner calls keep their existing disclosure;
a relative wrapper called with a titled inline callback that uses an `it` or
`test` parameter in registration position is disclosed without resolving the
other file. These calls share the same eight-expansion budget.

Amended 2026-12-23 (#20184): a same-file wrapper the reader refuses is
disclosed, not only when its helper writes the runner's callback inline. Two
forms raise `typescript_test_extraction_partial` with their line, and neither
earns reach or credit. First, an unindexed call of a test runner the file binds
(an import, a `require`, an alias or a member of the runner module) with a body
that is written inline, forwarded by name (`vIt(label, body)`), wrapped
(`body.bind(null)`) or spread (`vIt(...args)`), as a statement, an initializer
or a returned value (`return vIt(label, body)`). Second, the runner handed to an enclosing
function's parameter: by name, as one side of a choice, or in an object or
array literal (`fn(vIt)`, `fn({ it: vIt })`). Its shape reads `test runner
passed to a callback`. Reading the runner's name here needs its scope only:
`eval`, a write to `this` or the runner escaping into a call does not silence
the disclosure, and a call on `describe.skip` keeps what it holds dormant.

A wrapper whose every call was written out stays silent, and so does a
top-level helper that only forwards the body once every wrapper that names it
was; a shared helper with code of its own (the adapter above) stays disclosed. `RUNNER.skip`, a title
without a body and a literal in the body's place raise nothing. The disclosure
does not decide whether a helper or wrapper is ever called, so an unused one is
disclosed. Any other spelling stays silent, among them: a runner held in a
mutable variable, a default parameter or a named object; a runner called
through `?.`, `call`, `apply`, `bind`, `Reflect` or a computed member; a
registration inside a literal or with a chained `.then`; a callback invoked
through another name, `?.` or `Reflect`; a wrapper written as an object method; a
registration with no title; and one whose `skip` option is not a literal.

A local Vitest table helper can supply a related-test location without expanding
its rows (#18542). The file must call the helper directly with an imported
function. A `describe` callback must iterate the supplied table and register an
active `it` or `test` whose callback calls that function parameter. The reader
accepts a table used directly or normalized with `Object.entries(...).map(...)`.
Rebinding the function, replacing the table with an unrelated value, or passing
the table to an unknown function withholds the relation. The report groups the
dynamic registrations at the helper call line and leaves their oracle strength
unknown.

A call of such a helper is read through the helper's registrations when the
call itself shows they run (#19086). Each registration is then read as written
for the imported function the call passes, at its own line and with its own
assertions, and no longer counts as an unindexed test. All of the following
must hold; otherwise the call keeps the #18542 relation above:

- the table argument is a literal with an entry written out: an array with at
  least one element that is not a spread and with no hole (a hole is an
  `undefined` row, on which the loop body throws), or an object with at least
  one plain, non-computed property other than `__proto__`. A spread or a
  computed key beside it can add entries, never remove that one. The table
  names only globals and other imports: not the function passed, nothing of
  Vitest's (`expect.anything()`), no local of the file;
- every other argument of the call is a string, number or boolean literal or a
  template without substitutions;
- the helper holds nothing ahead of `describe` except, at most,
  `if (!Array.isArray(T)) { T = Object.entries(T).map((e) => ...); }` whose
  arrow has an expression body that names nothing but its one parameter, and
  the file leaves `Object` alone (Rule 21b's screen). An object table needs
  that statement;
- the `describe` callback holds only declarations without an initializer ahead
  of the loop, the loop is `for (const row of T)` or `for (let row of T)`, and
  its body holds only `const` / `let` declarations and registrations, none of
  which can leave the loop early. A header that takes each row apart
  (`for (const [input, expected] of T)`) needs an array table whose rows are
  all written out and fit the pattern, as Rule 21b reads them: a row it cannot
  take apart throws while the file is collected, and nothing registers;
- the function parameter is named nowhere in the file except as the callee of
  the calls inside the registration callbacks, and the helper does not name
  the import, so no expected value is computed from the function under test
  outside the registration;
- the file binds the imported function's name exactly once, and likewise each
  import the registration reads (`expect`), so no local of the helper can be
  read as the import;
- the registration's title assigns nothing;
- every call of the parameter inside the registration callback sits on one
  line and is at least as long as the import's name. The reading replaces the
  callee in place (`(function_ as unknown as F)(...args)` reads as
  `normalize(...args)`), so lines and offsets stay those of the file.

Three further shapes read the same way (#19527):

- the table argument may be a name instead of a literal when a top-level
  `const` statement with that one declarator stands before the call, binds a
  literal table that meets the condition above, and the file binds the name
  once and names it nowhere else. A `let` or `var`, a second use (another
  call, `cases.pop()`, a read inside the helper), a destructured binding and
  a declaration after the call keep the #18542 relation;
- an object table's written-out entry may have a numeric key (`{ 1: '/1' }`);
- the registration callback may bind the call's result in a declaration
  (`const result = function_(...args); expect(result)...`) when every later
  statement of the callback is an expression statement or a declaration, so
  no `if` stands around the assertion. What the later assertion observes
  through that name is judged as for a test written directly.

A parameter name shorter than the import's name is still not rewritten.

A registration stops counting as an unindexed test only when every call of the
helper is credited; one call with a table that may be empty keeps the
`typescript_test_extraction_partial` limitation for the file. Row values are
not followed: an expected value taken from the row stays a dynamic argument
(`typescript_dynamic_assertion_unresolved`), and a row the loop body cannot
use under a plain row name (`row.pop()` on a row that is not an array) is not
detected; that suite stops at collection for every version of the function. What the registration's own assertion
observes is judged as for a test written directly, with the same limits. Code
outside the file that changes a built-in the helper uses (a side-effect import
or setup file replacing `Array.prototype.pop`) is outside the static model, as
for Rule 21b.

The file-level passes follow the expansion rather than the declaration. A
committed snapshot (RIPR-SPEC-0258) counts the file's snapshot calls with each
fully expanded factory's declaration left out and each expansion in, so two
calls of one factory each earn their own entry when their titles join to
different keys. The partial-extraction disclosure skips a fully expanded
factory's own registrations, still discloses a registration an expansion
dropped, and names the call's line. A rendered pointer to an expanded test's
assertion names the call's line; the assertion's own line stays an offset from
the call, which the classifier indexes.

**Rule 20. A test registered under an unevaluable `if` is reached, never credited (#10438).**
A `test` / `it` call (or a `describe` holding them) inside an `if` statement
whose condition is not a constant, such as a platform or environment guard
(`if (isWindows) { test(...) }`), is indexed for reach, in the consequent and
in the `else` branch. Whether the branch runs is unknown to static analysis,
so the test records the guard (`!(cond)` for the `else` branch; nested guards
join with `&&`), keeps no assertion, and its admission stays unresolved. When
every oracle-eligible related test of a finding is guarded, the finding reads
`static_unknown` (reach yes, observation and discrimination unknown), never
`weakly_exposed` or `exposed`: a guarded test that does run may well pin the
change. An unguarded related test decides the finding as before. The finding and the
outcome name `typescript_conditional_registration` with the guard and its line.
A constant condition keeps its existing reading.

Amended 2026-12-11 (#17986, focused registration): Jest, Vitest, mocha, AVA
and Playwright run only the focused tests of a file that holds a focused
registration (`it.only`, `test.only.each`, `describe.only`,
`test.describe.only`). A test of such a file that is not itself focused and
has no focused enclosing suite is read under this rule, with the focused
registration as its guard: indexed for reach, no assertion kept, and the
limitation says the runner skips the file's other tests. A test inside a
focused suite keeps its reading, also beside a focused sibling, where the
runners disagree. A file that imports `node:test` keeps its reading: that
runner honours `only` just under `--test-only`. A member named `only` on
any other object is not a focus.

Amended 2026-12-30 (#17986, other spellings of a focus): `fit(..)`,
`fit.each(..)(..)` and `fdescribe(..)` with a title and a body are focused
registrations too, unless the file binds `fit` or `fdescribe` itself. So is a
test or suite registered with a literal `{ only: true }` options object in a
file that imports `vitest`; Jest and mocha read no such object. The limitation
names the spelling.

Amended 2026-12-24 (#17986, files a Vitest config leaves out): Vitest runs
the files its `test.include` patterns match (by default
`**/*.{test,spec}.?(c|m)[jt]s?(x)`) minus those its `test.exclude` patterns
match, relative to the config's directory. A test file that imports `vitest`
and that the one readable config above it leaves out is read under this rule
with that selection as its guard: indexed for reach, no assertion kept, and
the limitation says the file is outside what the config runs. The config is
read only when it is the single `vitest.config.*` (or, without one, the
single `vite.config.*`) of the nearest directory that has one, no directory
above holds another, no workspace file is named like a second Vitest setup,
its default export is an object literal or one `defineConfig` call around
one, and its `include` and `exclude` are arrays of string literals in a glob
dialect read exactly (`*`, `?`, whole-segment `**`; `include` also brace and
`?(..)` / `@(..)` groups). A spread, `extends`, `mergeConfig`, a moved
`root` or `dir`, `projects`, `workspace`, `includeSource`, `typecheck`, a
negated or non-literal pattern, a `package.json` script that runs `vitest`
with a file filter, `--config`, `--root`, `--dir` or `--project` or after a
`cd`, a path
segment that starts with `.`, or another workspace file that loads the test
file keeps the earlier reading. So does a project where the `package.json`
beside the config does not run `vitest` in a plain form, or where another
`package.json` between the file and the root runs it: Vitest's root is the
directory it is started in, and it looks for its config from there upward,
so only a script beside the config is known to read it with these patterns.
Title filters (`testNamePattern`), files
that use Vitest globals without importing it, and Jest configs are not read
by this rule (both are read by the amendments below).

Amended 2026-12-24 (#17986, Vitest globals files): a test file that loads no
runner module is read the same way only as a Vitest globals file. The
config's `test.globals` is the literal `true`, no module the file loads is
named like a runner's own, and no `package.json` between the file and the
analysis root names another test runner in a script, in a dependency table
or as a top-level config key. A script that starts Jest or Karma under
another name (`react-scripts test`, `ng test`) or that names a test path
(`node test/m.test.js`) counts, and so does a runner's own configuration file
(`jest.config.js`, `.mocharc.json`, `karma.conf.js`, `bunfig.toml`,
`deno.json`) in any directory between the file and the root. Another runner
named there may run a file Vitest leaves out, so the file then keeps its
reading. Runner names are
matched as substrings, which only ever keeps more readings than it needs to.

Amended 2026-12-30 (#17986, files a Jest config leaves out): Jest runs the
files below its `roots` that `testMatch` matches (by default `__tests__/` and
`*.test.*` / `*.spec.*`), minus those `testPathIgnorePatterns` or
`modulePathIgnorePatterns` match. A test file that imports `@jest/globals`, or
that loads no runner module where no other runner is named (as for Vitest
globals above), is read under this rule when the one Jest config above it
leaves it out. That config is a single `jest.config.*`, the `jest` key of
`package.json`, or Jest's defaults, in one directory whose `package.json` runs
`jest` in a plain form. It must be an object literal without a spread or a
computed key; `testMatch` and `roots` are literal strings. `testRegex`,
`projects`, `rootDir`, a `preset` other than `ts-jest`'s, a second Jest config
in the workspace, a script with `--config`, `--roots` or another flag that
changes which files are tests, a path segment that starts with `.`, or another
workspace file that loads the test file keeps the earlier reading. An ignore
pattern counts only when it is a literal path, optionally after `<rootDir>`;
any other expression is passed over, which keeps the file. `testNamePattern`
and a focus written as `fit` or `fdescribe` are not read.

**Rule 21. A test registered in a loop over data static analysis cannot enumerate is reached, never credited (#10501).**
A `test` / `it` call (or a `describe` holding them) inside a `for...of`,
`for...in` or `.forEach` callback whose iterable is not a known non-empty
literal (a file listing, a parameter, a call result) is indexed for reach under
the loop head as its guard (`for (... of data)`, `data.forEach(...)`; a nesting
`if` joins with `&&`). The loop may run zero times or many, with titles and
counts unknown, so the test keeps no assertion, its admission stays unresolved,
and the finding reads as under Rule 20: `static_unknown` when every
oracle-eligible related test is guarded, otherwise decided by the unguarded
tests. A loop over a known non-empty literal keeps its expansion (Rule 13). A
loop variable or callback parameter named `test`, `it` or `describe` is not
descended. The dropped-registration disclosure no longer fires for these shapes.

**Rule 21b. A registration loop reads a literal table through its rows (#18939).**
A `const`, `let` or `var` bound to an array or object literal carries the
literal's shape:
arrays element by element, objects property by property, constants as truthy or
falsy, and everything else (a call, a name, a spread, a hole, a computed,
repeated or `__proto__` key, an accessor, an object with an own `length`,
`toString`, `toLocaleString` or `valueOf` key, since a `.length` read or a
`join` would reach it) as unknown. A `for...of` over that
name, over `Object.entries`/`keys`/`values` of it or over an inline literal, or
a `.forEach` over that name or an inline literal, binds each name of its header
pattern to the values it takes across the rows; a name with a default, a rest
element, or a key the pattern reads twice (`{ cases, cases: alias }`) stays
unknown, as does every name of an object pattern holding a computed or
numeric key (`{ cases, [k]: other }`, `{ '1': cases, 1: other }`), and a `.forEach` callback that
declares more than the row and its index, or a rest, binds nothing, since
the further parameter is the array itself. A loop over such a binding is
read only when every row fits its header pattern (an array for an array
pattern, anything but a falsy or unknown value for an object pattern), since
a row that does not throws while the file is collected, so a loop whose
known rows do not fit its header is not walked as running and binds no name; a table is read only by statements after its
declaration; and an
`import r = t.x` alias anywhere in the file withholds every table. Two
readings follow, and both
need the values to be known:

- a loop over such a binding (`for (const [a, b, todo] of cases)`, where
  `cases` came from `for (const [platform, cases] of Object.entries(globs))`)
  is known to run when one of the arrays it can hold has a row, so it is walked
  as a loop over a known non-empty literal instead of guarded under Rule 21;
- an `if (flag)` or `if (!flag)` around a registration is decided per arm: the
  arm some row takes is walked without a guard, and the other arm stays guarded
  under Rule 20. Inside a decided arm only bindings with one value are still
  read, because which rows reached the arm is not tracked, so a second flag
  test or a loop over a per-row binding inside it is guarded again.

Both readings take the values from the rows that reach the registration
(review of #19085). A loop over a per-row binding runs only on the enclosing
rows whose value has items, so inside it the other names of those rows keep
only those rows' values, and a name with several values bound by any other
loop is no longer read: `for (const [run, cases] of [[false, [row]], [true,
[]]])` around `for (... of cases) { if (run) it(...) }` stays guarded, since no
one row both sets `run` and has a case. A `for (var ...)` header binds no known
values: a `var` is one variable for every pass, and a deferred `describe`
callback reads it after the last pass. A `.forEach` whose callback is a
generator is not walked, since `forEach` discards the generator without running
its body.

A `let` or `var` counts like a `const` while the file never writes the name
again. A `var` also needs to be the only `var` or `function` of that name in
its function, since those share one variable whatever block they are in, and it
counts only for the statements after it: before its initializer runs it reads as
`undefined`, and `for (const key in undefined)` runs no pass. The same three
conditions decide which name is a known non-empty literal under Rule 21.

The literal says what runs only while the file leaves it as written. One pass
over the file records how each name is used, and every use is unsafe unless
listed (an allowlist). For the first-level reading of Rule 13 (the table is not
empty) the container must be untouched: no member write at any depth
(`rows[0][0] = 3` and `rows[0][1]++` change the table as written as much as
`rows[0] = [3]` does, #22733), `delete`, mutating or
unrecognized method call, rebinding, alias, or use as an argument; reads of
`.length`, index reads, `includes`/`indexOf`/`join`, `slice`/`concat`/`flat`/
`at`, `push`/`unshift` (which only add), a spread (`[...rows]`), and
`JSON.stringify(rows)`, `Array.from(rows)`, `Object.freeze(rows)` and
`console.log(rows)` with that one argument are allowed. The method rules name
the array built-ins, so a table bound to an object, or a binding with an object
among its values, is withheld once the file calls any method by name on it:
an object literal can define its own `includes` (review of #19085). A file
with a backslash anywhere runs the pass whatever its loops look like, since
`rows.forE\u0061ch(...)` is `forEach`. A callback method (`forEach`, `map`, `filter`,
`find`, `some`, `every`, `flatMap`, `reduce`, ...) is allowed only with a
callback written in place that declares no parameter for the array the runtime
passes last (at most element and index; accumulator, element and index for
`reduce`; no rest). A computed method call (`rows["pop"]()`), a member used as
a template tag, `expect(rows)` and `it.each(rows)` are unrecognized uses. The
built-ins are trusted by name, so a file that declares or imports `Object`,
`JSON`, `Array` or `console`, writes a member of one (`Object.entries = ...`),
uses one as a value (`Object = ...`, `const O = Object`,
`vi.spyOn(Object, "entries")`; naming the constructor in `expect.any(Array)`,
`expect(x).toBeInstanceOf(Array)`, `new Array(2)`, `Array(2)`,
`x instanceof Object`, `typeof Object` or a type position is not such a use),
reads its `prototype` other than as `X.prototype.method.call(...)` /
`.apply(...)` or reads a computed member of one, uses `globalThis`, `global`,
`window` or `self` as a value, or roots a member chain at one that names a
built-in, `eval`, `Function` or `Reflect` in any link, has a computed link, or
starts with another name of the global object (`frames`, `top`, `parent`,
`opener`, `document`; `globalThis.fetch = ...` and `window.location.href` are
ordinary), reads a `constructor`, `__proto__`,
`getPrototypeOf` or `setPrototypeOf` member of anything other than
`expect(name.member...)` over a plain member chain or
`expect(Object.getPrototypeOf(x))`, uses `stubGlobal`
other than as `x.stubGlobal("name", ...)` with an ordinary literal name, or
reads `arguments`, withholds every table. `console` is the exception:
declaring, spying on, aliasing or writing it (`vi.spyOn(console, "warn")`)
withholds only the tables handed to a `console.*` call. This is a screen,
not a proof: a built-in replaced from another module or a setup file, or
through a spelling built to hide it (`vm.runInThisContext`, a string
assembled at run time), is outside the static model. For the row readings above the
contents must also be untouched: the name is declared once in the file,
iterated at most once, and its elements are reached no other way. `eval`,
`Function` or a `with` statement anywhere in the file withholds every table.
The pass is scope-blind on purpose: a same-named local counts against the
table.

A statement that can leave its statement list early (a `return`, or a
`continue`/`break` that targets an enclosing loop or a label outside the
statement; nested function bodies are not entered, and `done: { break done; }`
ends only its own block) guards every later registration in that list with
`no earlier exit at <statement>`: `if (row.skip) continue;` may skip the
registration on every pass. A registration written before the exit keeps the
first-level credit of Rule 13, since the first pass reaches it. The row
readings above need every row, so a `for...of` whose body can end the loop
early (a `break` that targets it, a labeled jump, a `return`) binds no known
values: `if (run) { it(...) } break;` and `if (stop) { break; } else { it(...) }`
stay guarded. A `throw` is not an exit here: it fails the file's collection,
which the run reports.

Before this rule a table emptied by `rows.length = 0`, `rows.splice(0)` or a
`delete`, and a registration behind `continue`, `break` or an early `return`,
were credited and could read `exposed` with no test registered. They now read
as Rule 21 loops do: reach yes, `static_unknown`, with the
`typescript_conditional_registration` limitation naming the guard.

**Rule 21a. A `#private` class method is an owner whose reach is unknown (#10440).**
A direct ordinary method of a top-level class declared with a `#name` key is extracted as an owner named with its
`#` (`#calculateDelay`), so a change inside it no longer reads as a
`typescript_owner_extraction_partial` gap with no finding. No test can call it
by name, and reach through a public method of the class (`this.#name(...)`) is
not modeled, so an empty relation set says nothing either way: the finding reads
`static_unknown` with reach, observation and discrimination unknown, never the
confident `no_static_path`, and a public caller's assertion earns it no credit.
String-literal, numeric and computed method keys, private accessors and
function-valued private fields keep the partial-extraction disclosure. Private
methods, accessors and function-valued fields nested inside an enclosing owner also keep that disclosure, and their
changed lines must not borrow the enclosing public owner's test credit. The
disclosure counts affected files, not methods or changed lines. Human stop
reasons, actionability and preview cards must not invent a candidate test path
or prescribe an assertion for this unknown. Resolving the call chain from the
tests' public entry, extracting nested private owners and disclosing a wholly deleted private member (boundaries come from candidate-side source, so removing the entire method stays a silent gap) are future work.

**Rule 21b. An owner a computed module load may reach is unknown (#18359).**
A test file that both lists files (`readdir`/`readdirSync`, a `glob(...)`/`globSync(...)` call or `import.meta.glob`) and loads a
module by a non-literal `import(...)` or `require(...)` (for example
`import(resolve(dir, name))` over a fixture directory) may load any workspace
source file under its own directory. A loader at the workspace root puts
nothing in scope, and more than 2,000 candidate files put nothing in scope.
When a changed owner has no related test and one of those candidate modules
imports it (resolved through the re-export index), the finding reads
`static_unknown` with reach, observation and discrimination unknown and names
the loader file, its computed-load line and the importing module, never the
confident `no_static_path`. Its stop reason is unmodeled transitive reach, not
an assertion in an unresolved callback. The rule relates no test and credits no
oracle; an owner with a related test keeps its ordinary verdict. A literal
load, a candidate module importing another name, an importer outside the
loader's directory and a computed load without a file listing keep the
confident negative. Both detections scan source text, so a file listing or
computed load that appears only in a comment or string still triggers this
unknown.

**Rule 21c. A package whose tests run under an unmodelled runner is unknown, not unreached (#16962).**
When the nearest `package.json` above the changed owner names a test runner
ripr does not model (`qunit`, `zora`, `@playwright/experimental-ct-*`,
`@japa/runner`), as a
dependency or as a `scripts.test` command word, and neither it nor the
workspace root manifest (or a `jest.config.*`/`vitest.config.*`/bun lockfile
marker) names a recognised one, an empty relation set says only that the suite
was not read. Recognised means Jest, Vitest, Bun, Mocha, Ava, `node --test`
(read from dependencies or `scripts.test` words, independent of `@types/node`,
which is typings) and every runner the admission module reads: its runner
modules (`uvu`, `ubqtest`, `tape`, `@playwright/test`, `node:test`, ...), `tap` and
`@tapjs/*`, and the global `describe`/`it` registrations of Cypress and
Jasmine. The downgrade consults admission's runner list rather than a second
one. `uvu` is therefore not an unrecognised runner: its imported `test`
registrations are read, and a package registering through `suite()` or helper
calls keeps `no_static_path` until those forms are modelled. The finding reads
`static_unknown` with reach, observation and discrimination unknown, a missing
line and recommendation that name the runner, category
`unrecognized_test_runner` and stop reason `transitive_reach_unresolved`, never
the confident `no_static_path`. A package with a recognised runner, with or
without an unmodelled one beside it, keeps `no_static_path`; a non-empty
relation set is unaffected. The rule only lowers confidence: it never produces
`exposed` or a repair packet. Reading unmodelled-runner test files is future
work.

A registration whose `test` / `it` is imported from such a package, or
from any other bare module name ripr does not read as a runner, is disclosed
as `test/it imported from a module ripr does not read as a test runner`, not
as a nested call, and its recovery does not ask for another test shape
(#21703).

**An import path that re-exports Vitest is Vitest (#21309).** `vite-plus/test`
is `export * from 'vitest'`, and `@effect/vitest` re-exports the same names and
adds methods to `it`. A top-level import or re-export declaration from exactly
one of these paths reads as one from `vitest`, so its tests, assertions and mocks follow every
Vitest rule. `it.effect(..)` and the other added methods stay unread. A
subpath (`vite-plus/test/browser`) and a mention that is not an import keep
their own name, so an import line that a program returns as text stays that
text. A package with `vite-plus` and no other runner in its
dependencies takes the framework name `vite-plus` and the verify command
`<launch> vp test run <file>`.

**Rule 22. A test inside `describe.skipIf(cond)` / `describe.runIf(cond)` is reached, never credited (#10629).**
Vitest's conditional suite factories take a runtime condition static analysis
does not evaluate. A `describe.skipIf(cond)('name', () => { ... })` or
`describe.runIf(cond)(...)` — including the untitled callback-only form
`describe.runIf(cond)(() => { ... })` (#10982) — is indexed for reach with the
factory call as its guard (`describe.skipIf(!existsSync(dist))`; nested guards
join with `&&`). Its tests keep no assertion, their admission stays
unresolved, and findings read as under Rule 20. A non-literal title is named
as for any suite; an untitled suite is named like a non-literal title; another
root (`runner.skipIf`) is not descended. An options
object that skips the suite (`{ skip: true }`) is honored as for `describe`, and
strict mode is read from the callback, not the title.

One test registered that way, `it.skipIf(cond)('name', fn)` or
`test.runIf(cond)('name', fn)`, active modifiers before the factory included,
is read in the same way (#22919). A literal `true` or `false` condition keeps
the test out.

**Rule 12. A named function passed as the callback is the test body
(2026-10-20).** `test("title", name)` runs the function `name`, so its body
supplies the test's assertions and owner calls, as an inline callback would.
The reference resolves only when `name` is declared exactly once in the file
as `function name() {...}` (not a generator, not exported) with no
parameters, in the same statement list as the registration (a function from
an enclosing `describe` or file scope is not resolved, because the test's
scope bindings come from the registration's scope), and every other mention of `name` in the file is the callback of
a titled `test` / `it` call (`.only`, `.concurrent`, `.sequential` allowed;
a title with an escape or a template substitution is not read). A call, a
reassignment, a same-named parameter or variable, an export, a second
declaration or the name inside a title leaves the reference unresolved, as
does any `.each` or `.skip` form, or an options object between the title
and the name (`test(title, { timeout }, name)`). Any unicode escape (`\u`) in the
file leaves every reference unresolved, because an escaped spelling of the
name would be invisible to the mention scan. The runner shadow checks of rule 3 read
the function body. Arrow and function-expression bindings (`const name =
...`) are not resolved.

**Rule 1. An awaited root registers.** An expression statement whose
expression is `await <root call>` at file or describe level registers
exactly as the bare call does. This covers the node:test ESM form
`await test("name", fn)`. It extends the `test` root RIPR-SPEC-0027 lists;
no accepted spec names the awaited form. An awaited subtest
`await t.test(...)` inside a test body is not a registration.
Before a bare or awaited registration contributes assertions, the existing admission
scanner must recognize its runner root at the call site. File-local helpers,
unrelated imports and enclosing callback/loop bindings cannot turn an unused
callback into test evidence. Bare roots use the same binding fence (#8959).
Hoisted `var` bindings remain visible in nested suites; block-local function
bindings in modules and strict scripts do not shadow a sibling registration.
A sibling suite's
helper is outside this lexical scope. Re-exports do not create local runner
bindings, and an ESM namespace object is not a callable registration root.
The CommonJS exemption requires an immutable runner declaration (a `const`,
or a `var`/`let` whose binding the file never writes outside its own
initializer: no assignment, update, `for` target or redeclaration, and no
`eval`/`with`/`\u` opacity, #9182; every occurrence must be a plain read or
call, so a parenthesised, non-null, cast or destructuring assignment target,
a `function`/`class` re-declaration and a `globalThis`/`this` member write all
refuse. A nested-scope shadow such as a `test` parameter is refused too,
fail-closed; a value TypeScript `import x = require('<literal>')` is such a
declaration too, because it compiles to a `const` binding TypeScript refuses
to write, and it also declares a namespace that `const { test } = x` or
`const test = x.test` picks from, #16370, while `import type x = require()`
binds no value) and
either ambient `require` syntax or an immutable loader created by a locally
imported `node:module`/`module` `createRequire(import.meta.url)`. Mutable loaders
or runner bindings and same-spelled helper factories remain uncredited.
Runtime module-mode and loader resolution are outside this static claim.
The resolved test/suite kind must agree with the supported local spelling.
Mismatched aliases (`describe as test` or `test as describe`) receive no trusted
test record and retain a typed partial-extraction limitation, including an
assertion-only callback with no nested test call. This does not expand aliases.

Skipped-suite disclosure resolves the referenced lexical runner binding, not
its spelling (#10169). Known runner imports and immutable aliases (including
namespace members) may establish a dormant suite callback. Parameters,
block/catch/loop/namespace locals, unrelated imports, writes and opaque code
cannot establish that fact. Only the dormant callback is omitted; evaluated
registration arguments and later siblings remain eligible for a partial
extraction notice. This disclosure rule does not expand test extraction or
oracle credit. Computed aliases, mutable aliases and unresolved flows retain
the conservative notice.

Runner values escaping through throws, iterable values, arrow returns, tagged
substitutions or computed member reads cannot establish dormancy. An ambient
global-object write removes only the written property name from runner
identity, for both bare and qualified reads of that name; a write through a
global-object name shadowed by a local still counts as a whole-file mutation.
The `x`-prefixed spellings (`xdescribe`, `xcontext`, `xsuite`, `xit`, `xtest`,
`xspecify`) are dormant runner roots.
Evaluated inline ordinary
function constructors and tags retain body registration notices; their parameter
shadows and uncalled function values remain separate from runner registrations.

Deno registrations (#15622). `Deno.test(name, fn)`, `Deno.test(name, options,
fn)`, `Deno.test({ name, fn })` (with `fn` a method, arrow or function value),
`Deno.test(options, fn)`, `Deno.test(function named() {})` and `Deno.test.only`
each register one test. An options object whose `ignore` is anything but a
literal `false`, or that has a spread or computed key, registers nothing, and
so does `Deno.test.ignore`. A declaration, import or registration-scope name
`Deno` shadows the runtime namespace, so its `.test` calls register nothing.
Assertion collection and the unused-closure reach mask read the same resolved
callback. Deno's standard assertions bind only from `@std/assert`,
`jsr:@std/assert[@range][/subpath]` or `https://deno.land/std[@version]/...`
(`/assert/` or `/testing/asserts.ts`): `assertEquals` reads as
`deepStrictEqual`, `assertStrictEquals` as `strictEqual`, `assert` as the
truthy `ok` call (it has no node-style members), and `assertThrows` /
`assertRejects` as the broad `throws` / `rejects`. Other exports, namespace
imports, look-alike specifiers and same-named local helpers stay unbound.
`t.step` bodies are not walked for assertions.

### Assertion collection

- Only the test callback's own statement list is walked, through blocks,
  `if`/`else`, loops, labels, `switch`, `try`/`catch`/`finally` and
  `with`. An assertion is read from an expression statement or a
  `return` argument, after removing one `await`.
- (Amended 2026-10-16, #8242.) A `try` body with a catch handler supplies
  no assertions: the handler can swallow a synchronous assertion failure or
  an awaited rejection. This is conservative even when the handler rethrows
  or the protected body returns a promise without awaiting it. Catch-handler
  and finally assertions, and a try body with no catch, retain collection;
  an enclosing caught try still withholds those nested assertions. This is
  not general analysis of abrupt completion in finally blocks. Withheld
  assertion-like syntax remains unresolved admission, not established absence.
- (Amended 2026-10-22, #9685; decision 20.) The one exception to the
  handler rule: a handler that is exactly `catch (e) { throw e; }` passes the
  failure through, so its try body keeps collection, for a synchronous
  assertion and an awaited rejection alike.
- (Amended 2026-10-17, #8508.) A `finally` that can replace its `try`'s
  completion withholds the try body's and catch handler's assertions: any
  `return` or `throw` outside a nested function, or a `break`/`continue`
  whose target lies outside the finalizer, discards a rejected awaited
  matcher. The test is over-approximate (a `throw` the finalizer itself
  catches still withholds). The finalizer's own assertions, assertions
  outside the `try`, and benign finalizers keep collection. This is not
  general promise dataflow or runner semantics.
  In particular, this rule does not detect a finalizer that fails through an
  expression rather than an explicit jump, such as
  `finally { await Promise.reject(error); }` or `finally { null.x; }`.
  Those failures can replace the pending completion at runtime, but do not by
  themselves trigger this rule's withholding of the try/catch assertions
  (#8613).
- (Amended 2026-11-11, #8286.) A returned or awaited `.then(callback)`
  supplies no assertions when the callback is a `function*` or
  `async function*` expression, with zero or one parameter: a native promise
  invokes it only to create an iterator, so its body never runs. Ordinary
  and async function and arrow callbacks keep collection, as does an
  independent assertion beside the dormant callback. Withheld assertion-like
  syntax remains unresolved admission, not established absence; a test whose
  only assertion-like code is in the dormant callback reads `static_unknown`
  (RIPR-SPEC-0246 rule 4). This is not general generator execution, iterator
  consumption or promise type analysis.
- An assertion inside a nested callback (`forEach`, `act`, a
  subtest) or inside a declaration initializer is not collected, except
  the three forms RIPR-SPEC-0246 rule 2 names and the polling `waitFor`
  callbacks rule 31 reads.
  For a `waitFor` that rule 31 does not read, when the only statement of a parameterless test arrow is
  `await waitFor(() => expect(owner(...)).toBe(...))`, the finding names
  `typescript_test_extraction_partial` at the inner assertion (#6594).
  This also covers other recognized direct matcher calls and a callback
  block with that single statement. Both callback arrows must be
  parameterless. The names must be ambient globals or named value imports
  of `waitFor` from Testing Library DOM or React and `expect` from Jest,
  Vitest or Bun. This disclosure grants no callback execution credit.
  Like every named TypeScript limitation it applies to the whole finding:
  the repair packet is withheld while it is present, including when
  another related test holds a collected assertion.

**Rule 11. An inline literal table reads one concrete case per row.**
Added after the TypeScript verdict corpus (#6686, #6654) showed
`test.each` tables that pin a boundary scored false actionable. When a
`test.each` / `it.each` table is an inline array, in the same call, of
at most 64 rows that are each an inline array of literals, and the
callback's plain parameters bind the row positions one to one, each row
reads as the callback body with each parameter replaced by that row's
literal: the input literals reach the boundary witness and the expected
literal is the assertion's expected value, as a hand-written test per
row would. Anything else keeps the row-parameter assertions and
`typescript_table_case_unresolved`: a table held in a variable, a spread
or non-literal cell, object rows, destructured, defaulted or rest
parameters, a row whose length differs from the parameter count, a
parameter used other than as a plain read, a parameter re-declared or
shadowed in the body, a nested `function`, a template substitution, a
regular-expression literal, a non-ASCII parameter or callback body, or a
substituted body that does not re-parse.

Amended for #21475: a type on the table, on one of its rows or on a cell
(`[...] as const`, `[...] as any[]`, `[...] satisfies Row[]`, `<Row[]>[...]`)
and parentheses around it are erased before the test runs, so they are looked
through, for array rows and object rows alike. A table whose elements are plain
literals (`it.each([0, 5])`) hands each element to the callback as its one
argument, and reads one case per element when the callback takes exactly one
parameter.

Amended for #9533: a `for (const [a, b] of rows) { ... }` loop over a
test-local table reads the same way. `rows` must be a top-level `const`
in the test body holding an inline array of literal rows, declared before
the loop and named nowhere else in the body (a `rows.push(...)` or a second
read could change what the loop sees), and the destructuring must be plain
`const` identifiers matching every row's length. The loop body must be a
block with no `break`, `continue`, `return` or `throw`, which could end
the loop before a row runs, and no branch or inner loop (`if`, `else`,
`switch`, `while`, `for`, `try`, `?:`, `&&`, `||`), which decides per row
whether an assertion runs, so a substituted literal would credit rows it
never reaches. Anything else keeps the loop's own assertions (a
non-literal cell, a table that is a call result or a parameter, a `let`,
a table declared after the loop, a row longer or shorter than the
pattern, a non-block body, `for await`, a non-ASCII parameter or body, a
loop variable re-declared in the body, and every condition that already
refuses an `.each` row).

Amended (#11196): an object-row table reads the same way when its rows
are plain object literals and the callback reads them as `row.key`.
Two forms qualify. (1) `test.each([{ input: ..., out: ... }, ...])(title,
(row) => ...)` with one plain identifier parameter, or one object pattern
of plain `key` / `key: local` bindings (no default, rest, nested pattern or
computed key). (2) `const tests = [{ ... }, ...]; for (const t of tests) {
test(title, () => ... t.key ...); }` where the table is a `const` array
literal in the same statement list as the loop, named exactly twice in that
list (its declaration and the loop header, so no reassignment, `push`,
index write, spread, alias, `concat`, `.map` derivation or export can
reach it), the list holds no `eval`, `with` or `\u` escape, the loop body
is exactly one test registration, and the callback takes no parameter.
Each row is an object literal with no spread, computed key, method,
accessor, duplicate key or `__proto__`. Every key the callback reads must
hold a one-line literal in EVERY row: a scalar, `undefined`, or an
all-literal nested array or object under the #11255 vocabulary. One row
that misses the key, or holds an identifier, call, template, spread cell
or `Number.POSITIVE_INFINITY`/`NaN` (outside the literal vocabulary),
leaves the whole table unresolved. The row parameter may appear only as a
plain `row.key` read (a spread of an array cell is a plain read); a bare
row, `row[key]`, `row?.key`, an assignment, a declaration or shadowing
parameter is refused. Every `row.key` read, scalar or container, resolves only when the
callback is exactly one `expect(..).matcher(..)` statement and the read is
a direct argument of the call that is the whole argument of `expect(` or of
the matcher call. A complete `//` or `/* */` comment before, after or
between the parts of that one statement is not code and does not count as a
second statement (#12494); a comment inside the call's brackets, or an
unterminated one, still refuses. A second statement, or a read wrapped in parentheses, a
comma list, `void`, `delete`, an array, an operator, a further member
(`t.out.toString()`, `(t.input).pop()`) or an argument of any other call
(`Object.assign(t.input, ..)`, `fix(t.input)`) refuses the table. A
container (array or object) cell is shared by every read of the row, so it
is additionally read at most once. The `expect` it names must be a whole
word (not `myexpect(` or `x.expect(`).
One guard, applied to the whole call text (registration plus callback) of
every row-table entry path (`for...of`, `test.each` over arrays or object
rows, destructured and array-row parameters), refuses the table when code
(outside quoted text and comments) contains `eval`, `Function`, `with`,
`arguments`, `this`, `new.target`, any backslash (identifier `\u` escapes),
or any `/` outside a comment (a division or a regex literal is refused outright; the same words are also refused by a plain text count even inside strings); the object-row `for...of` form and the
array-table `for...of` form (#9533) also ban `eval`, `with` and `\u` anywhere
in their statement list (one shared helper). A destructured
scalar local is a copy of the cell, so it is exempt from the lone-`expect`
rule that every `row.key` read obeys. A destructured container local is not a
copy: it references the row's array or object. It is safe only because the
callback is a single `expect(..).matcher(..)` statement, the local is read at
most once as one direct argument with no trailing member, and the local is not
reassigned. A pattern that repeats a row key
(`({ input: a, input: b })`) refuses the table, and in the `for...of` form
the loop parameter may not appear in the registration's callee or in any
registration argument other than the callback, except a title that is
exactly `t.key` or `t.key.toString()` over a scalar cell in every row.
The assertions of a
resolved table are the concatenation over its rows, each with that
row's literals, so the credit is an aggregate over the row set and the
existing classifier decides whether any row's input reaches the changed
boundary with a discriminating expected value; nothing here grants
credit by itself. A `for...of` table written `[..] as const` or `[..] as
T[]` resolves like the plain array (the cast changes no runtime value).
Tuple rows with array or object cells, rows whose cells span lines and
ragged rows keep `typescript_table_case_unresolved`.

### Recogniser order

Each assertion expression is tried in this order; the first match wins:

1. chai BDD `expect(...).<chain>.<terminal>`, only when the file binds
   chai `expect` or the chai module, or imports `expect` from `vitest`
   (Vitest's `expect` is built on chai and answers both APIs, #19166; the
   `@jest/globals` one does not, and a chain on it stays unread; a file
   that spells `<binding>.extend` on its Vitest `expect` keeps only step 2,
   since an added matcher can replace a chai terminal; other spellings of
   the call (a bracket member, a copy of the binding) and a matcher added in
   a setup file are not seen, as chai plugins are not for chai's own
   `expect`; `v.expect`, `.resolves`/`.rejects` ahead of a chai chain and
   Vitest globals with no import stay unread). A chai equality terminal
   takes the step 2 caps on `toBe`: a self-comparing dynamic expected
   (rule 9), a top-level asymmetric matcher, and an equality on a derived
   property (`typeof f(x)`, `[f(x)].length`) read `relational_check` / weak
   on either library's `expect`;
2. Jest/Vitest `expect(...)[.resolves|.rejects][.not].<matcher>(...)`;
3. execution-context receiver `<first param>.<method>(...)`, only when
   the callback has a first parameter that does not shadow an imported
   assertion binding;
4. `node:assert` or chai `assert` through an imported binding. A value
   import of the `assert` export of `vitest` is chai's `assert` (Vitest
   re-exports it, #20504); a type-only import, a re-export and another
   export under that name are not.

   An un-awaited, un-returned statement `expect(..).resolves|rejects..`
   collects nothing and reads `static_unknown` (#11535): the promise settles
   after the test body ends, so it cannot fail the test. Awaited, returned and
   expression-bodied forms are collected as before, except that an
   expression-bodied `forEach` callback floats (`forEach` discards its
   result) and collects nothing. `expect.soft(..)` and `.not.resolves` /
   `.not.rejects` follow the same rule. The rule is derived from
   jest and is conservative for vitest. Known limits: a test calling
   `expect.assertions(n)` and an expression-bodied subtest or a
   function-reference callback may be demoted although they would fail; this
   over-demotion is accepted (fail-closed). See RIPR-SPEC-0246 rule 4.

**Rule 2. Jest negation is an assertion with capped strength.** `.not`
between `expect(...)` (or `.resolves` / `.rejects`) and the matcher is
recognised. The negated matcher reads:

- `toBe`, `toEqual`, `toStrictEqual` and the relational list:
  `relational_check` / weak;
- the smoke list: `smoke_only` / smoke;
- `toThrow`, `toThrowError`: `broad_error` / weak, whatever the
  argument; the exact error payload override never applies under
  `.not`;
- the mock list: `mock_expectation` / weak;
- anything else, including snapshots: `unknown` / unknown with
  `typescript_custom_matcher_unresolved`.

A negated matcher operand is not an expected value: a negated assertion
has no `expected_value_or_variant` and no `typescript_oracle_expected`
evidence line, so RIPR-SPEC-0087 G-C never borrows it as a concrete
expected value. A test whose only assertion is negated no longer reports
`typescript_oracle_helper_gated`. Implemented 2026-10-18 (#8712);
`.not` composes with `.resolves` / `.rejects` in either order.

**Rule 3. `expect` must be a test-runner `expect`.** Step 2 accepts an
identifier callee `expect` only when that name is not bound in the file; or
is bound by an import from `vitest`, `@jest/globals`, `@playwright/test` or
`bun:test`; or is bound by destructuring the test callback's context
parameter (Vitest `test("x", ({ expect }) => ...)`). Any other binding of
`expect` makes step 2 produce no assertion: a file-level or test-body
declaration (`const`, `let`, `var`, `function`, `class`), another parameter,
or an import from any other module. Named exports of those declarations and
named default-exported functions/classes create the same local binding and
withhold matcher credit. A source re-export (`export { expect } from ...`)
creates no local binding. A chai-bound `expect` is read only by
step 1, so a chai chain step 1 does not know yields no assertion instead of
falling through to the Jest table. A renamed import (`expect as e`) and
`expect.soft` stay unrecognised.

### Jest and Vitest matcher table

`oracle.rs` `oracle_for_matcher`, after the error payload override:

| Matcher | Kind / strength |
| --- | --- |
| `toBe`, `toEqual`, `toStrictEqual` | `exact_value` / strong |
| Jasmine `toBeTrue()`, `toBeFalse()` (no argument; expected value `true` / `false`, as `toBe(true)` / `toBe(false)`) | `exact_value` / strong |
| `toThrow`, `toThrowError` without an exact payload | `broad_error` / weak |
| `toMatchSnapshot`, `toMatchInlineSnapshot` | `snapshot` / medium (strong for a literal inline snapshot, RIPR-SPEC-0247 rule 3, or a named committed entry, RIPR-SPEC-0258) |
| `toHaveBeenCalled`, `toHaveBeenCalledWith`, `toHaveBeenCalledTimes`, `toHaveBeenLastCalledWith`, `toHaveBeenNthCalledWith` | `mock_expectation` / medium |
| `toBeTruthy`, `toBeFalsy`, `toBeDefined`, `toBeNaN` | `smoke_only` / smoke |
| `toBeNull()`, `toBeUndefined()` (expected value `null` / `undefined`; `smoke_only` / smoke under the refusals of "Other assertion tables") | `exact_value` / strong |
| `toContain`, `toMatch`, `toBeGreaterThan`, `toBeGreaterThanOrEqual`, `toBeLessThan`, `toBeLessThanOrEqual`, `toHaveLength`, Jasmine `toHaveSize`, `toHaveProperty`, `toBeInstanceOf` (RIPR-SPEC-0249; strong for a predicate's class split), `toMatchObject` (RIPR-SPEC-0250; strong for a listed returned field) | `relational_check` / weak |
| any other matcher | `unknown` / unknown, `typescript_custom_matcher_unresolved` (a same-file strict-equality `expect.extend` matcher reads `exact_value` / strong, RIPR-SPEC-0262) |

Jasmine-only names are also common names for home-grown matchers, so
`toBeTrue`, `toBeFalse` and `toHaveSize` read `unknown` / unknown in a file
that mentions `extend` or `addMatchers`, with `.rejects`, or (for the
boolean pair) with an argument (#15627). Negated, they cap like `.not.toBe`. The
mention check is textual (comments and strings count, which only refuses
more); a registration in another file, such as a setup or helper file, is
not seen, the same limit `toBe` has.

`.resolves` uses the same table. For an unshadowed `expect` import from
`vitest` or `@jest/globals`, `.rejects.toBe`, `.rejects.toEqual` and
`.rejects.toStrictEqual` with exactly one concrete literal argument instead
read `exact_error_variant` / strong: they compare the rejected reason, so
they match an error path and cannot credit a normal return value (#7315).
The pinned reason credits a changed throw only when that line throws or
rejects a primitive (`throw "bad"`, `Promise.reject("bad")`) and the reason
equals its thrown message; on a message-only change (rule 4) both sides must
be primitive and the reason must equal exactly one of the old and new
messages. A substring of a message passes on neither version, and a rejected
`Error` never equals a string whatever its message, so neither is credit
(2026-10-14, #7944).
The existing literal admission also accepts safe all-literal objects.
Their rendered oracle retains `.rejects`. Dynamic arguments, unknown
bindings and implicit globals retain the existing table and limitations;
negated forms retain their existing admission rules. This bounded extension
is pinned by `typescript_rejects_literal_equality` and
`rejection_equality_tests`.

The rejected literal integrates the #6798 expected-value error-liveness
owner: `literal_rejection_credits` reads the pinned reason from
`expected_value_or_variant` (the promoted literal's `error_payload` stays
`None`). On a message-only change the pinned reason must separate the old
and new thrown messages; otherwise it must match the changed line's own
thrown message, so a reason the changed line never produces — the
unexercised second throw — reads `broad_error` / weak for that change.
`rejection_literal_cannot_expose_an_unexercised_error_branch` pins this
verdict.

A medium snapshot never reaches
`exposed` by itself, because only a strong oracle does; it carries
`typescript_snapshot_discriminator_unresolved`. A literal inline snapshot
(RIPR-SPEC-0247 rule 3) or a committed entry the test names
(RIPR-SPEC-0258) reads strong and can. A mock matcher never
reaches `exposed` either, even with a literal payload.

The exact error payload override reads `exact_error_variant` / strong for
`toThrow` or `toThrowError` (with or without `.rejects`) with exactly one
argument that is a string literal, an all-literal object, or a member path
whose first segment starts with an ASCII uppercase letter, and for
`.rejects.toMatchObject` with an all-literal object. A regex, a lowercase
identifier and a template literal stay `broad_error` / weak, except that a
template literal with no `${...}` substitution, no backslash and no line
break is exactly a string and reads as that string literal does, here, in
chai's `throw` (rule 10) and in every message comparison of rule 4
(amended 2026-12-10, #18987).

**Rule 4. A payload that passes on both versions is not exact.** A
payload whose whole text is `Error` reads `broad_error` / weak, because
every thrown error is an `Error`, unless both sides throw under the same
tokens before `throw`, one a primitive literal and the other a built-in
error class (`throw "bad"` changed to `throw new Error("bad")`, or back),
because no class check matches a primitive;
`globalThis.Error` already reads `broad_error` under the uppercase-first
gate. A second exception covers a message-only change: the changed line
is a `throw` line or a `Promise.reject(...)` line, and every token that
differs between its old and new text lies inside the message argument of
the thrown or rejected error (a literal in a condition on the same line
does not count). The message argument is the first argument of
`new X(...)` or `X(...)`, where `X` is a name or a dotted path with
optional type arguments (`new errors.ParseError(...)`, `errors.make(...)`,
`make<T>(...)`). Otherwise it is the whole thrown or rejected operand: a
literal, a name, a ternary, a sequence (`throw (log(e), e)`) or an
unclosed line. No message is read from a sequence, since it throws its
last operand, nor from an operand that continues past the message's
closing parenthesis (`throw ("a") + "b"`, `new Error("a").stack`). A
shape the reader cannot split falls back to the whole
operand rather than refusing, because a refused split leaves the
ladder's credit in place, and a shape it cannot read may only remove
credit. A changed string literal, a changed `${...}`
interpolation and an added or dropped operand inside a present argument
(`"limit " + max` against `"limit "`) all count; adding the argument
itself (`new Error()` against `new Error("x")`) does not. A factory's
first argument is read as its message even when it is another value
(`make(code, "a")`). A change to the class, factory or type arguments of `new X(...)` or
`X(...)`, to a later argument, or after the call does not count. A class inside an
operand that does not open with a call (a ternary choosing between two
`new` expressions) is part of the operand, so such a change counts, which
only removes credit. A respelling whose literals join to the same
message on both sides (`"unsupported currency"` against
`"unsupported " + "currency"`) does not count either. That exception
applies only when the changed tokens lie inside the message argument. A
change whose differing tokens are all literals anywhere in the thrown
expression (a later argument such as `cause: "x"` against `cause: "y"`)
is conservatively treated as message-only, so a payload on an unchanged
message gains no credit. A respelling that
needs runtime values to compare (two interpolations) is not recognised
and counts, which only removes credit; it keeps the ladder's reading (amended 2026-10-14;
before that, only changed string literals counted). On such a change a
payload credits only if it separates the two versions: it matches
exactly one of the old and new messages. A test that passes on the new
side and one that pins the old message and fails on the new side both
discriminate the change; a payload that matches both, or neither, does
not. A class payload
(`TypeError`, `Errors.ParseError`) reads `broad_error` / weak, because
the same class is thrown on both versions. A string payload is a
substring match in Jest and Vitest, so it reads `exact_error_variant`
only when it is a substring of exactly one of the old and new messages.
Each message is
that side's message argument with adjacent literals of a `+` chain
joined (`"ba" + "d"` is `bad`); when any operand of that chain is not a
literal, the payload reads `broad_error` / weak. A literal respelled
with the same value (`"bad"` to `'bad'`) is not a changed token. `toThrow("blank")` after
`"not blank"` changed to `"blank"` reads `broad_error` / weak. On any
other change, class and string payloads keep
RIPR-SPEC-0097's reading: a class swap, or a changed condition that
decides whether the throw runs, can fail a class check (the seam family
filter still decides the class; see example 13). An object payload is
unaffected.

When both messages are readable and distinct, an exact assertion may
still leave the changed message unobserved (#6594). If the strongest
credit for the error path is `broad_error` and the message discriminator
is missing, the observation explains this difference. The related test
keeps its extracted `exact_error_variant` and strength under
RIPR-SPEC-0224. Confidence records the unconfirmed observation. The
suggested assertion should match just one of the two messages. An
unchanged message with a changed `cause`, an unreadable message or a
bare `toThrow()` alone does not justify that suggestion.
If the assertion's callback never calls the edited function (#19535),
or cannot be tied to a call of it, the observation names the callback
instead, because the asserted message may already match only one of the
two.

A third exception mirrors the second for a class-only change (#17989):
both sides construct a built-in error class under the same tokens before
`throw`, the two classes differ, and every other token of the line is
the same (`throw new RangeError("negative value")` changed to
`throw new TypeError("negative value")`). A built-in error's message is
its first argument, so both versions carry the same message for the same
call, and a payload that reads only the message passes on both. On such a
change a string payload and a Jest or Vitest regex payload read
`broad_error` / weak, and so does an all-literal object payload of
`toThrow`, which Jest compares by `message`. An object payload of
`.rejects.toMatchObject`, `node:assert` or AVA credits only when it has a
top-level `name` key. A `node:assert` regex is tested against
`String(err)`, which starts with the class name: a plain anchored one
credits when it equals exactly one side's `Name: message`, and any other
anchored regex only when it spells the old or the new class name right
after `^`. A class payload keeps its reading (`toThrow(RangeError)` reads
`exact_error_variant`). A user error class may build its own message, so
a change that involves one is not read as class-only and keeps the
ladder's reading.

An object payload of `.rejects.toMatchObject` compares only the fields it
lists (#20319). When one replaced line edits the arguments of a thrown
`new X(..)` or `Promise.reject(new X(..))`, the payload credits only when it
lists a field those arguments can move. For a built-in error class these are
`message`, `stack` and `cause`. For a class of the same file they are the
fields its constructor builds from the edited argument: a parameter
property, an assignment `this.x = ..`, and the arguments of `super(..)`
followed into the parent. `toMatchObject({ code: "E_BAD" })` with
`code = "E_BAD"` as a class field stays the same when the message changes and
reads `broad_error` / weak. A class of another file, a constructor this
reading does not follow, and a payload with any other matcher keep the
ladder's reading. So does an error the test may not see as thrown: the throw
stands in a `try` block or before a promise handler of the owner, inside a
callback handed to another call, or the matched expression is not itself a
call of the owner. A name the file binds itself (`import { SyntaxError } from
"./errors"`) is no built-in class. An edited argument that reads a member which
the old one read only behind a guard (`user ? user.name : "?"` to `user.name`)
can throw an error of its own, and the payload keeps the ladder's reading too.
The guard must be about the value the member is read of: a truthy value, a
comparison, `typeof` or `instanceof`. The payload loses exact credit when each
member the new argument reads is safe: with `?.`, of `this`, or of a value that
the arguments show to be neither `null` nor `undefined`, by a guard or because
the old call always read a member of it. A new `"name" in user` in the
arguments makes a new read unsafe unless `user` is known to be an object,
because `in` throws for anything else. An edit in which each new argument reads only
members that its old one names also loses exact credit when nothing shows that it dropped a
needed guard: the dropped guard was about something else
(`debug ? user.name : "?"`), the new one still asks for the value in another
way, or the test of an `if` around the throw read a member of the value or
asked for it. ripr does not follow `switch`, loops and statements before the
throw (`if (!user) return`), so a guard they made needless still counts
(amended 2026-12-28, #22004).
When a caller of the owner is tested, a payload that lists no moved field
reads `static_unknown` instead ("Tested callers").

Every error payload, on any change, also reads `broad_error` / weak when
the test body names the owner as a whole word but the payload's actual
argument does not (amended 2026-12-10, #18869; a built-in error instance
payload such as `new TypeError('...')` follows the same rule, pinned
2026-12-20, #18876). The thrown callback of
`assert.throws(() => parseStrict(''), { message: 'invalid media type' })`
runs `parseStrict`; a separate `assert.strictEqual(parse('Text/HTML'), ...)`
in the same test relates the test to `parse`, but the payload never reaches
`parse`'s changed line. A plain local callback (`assert.throws(bad, ...)`)
is read through its one-line `const` / `let` / `var` binding or
`function bad(` line in the body, with or without a type annotation
(`const bad: () => void = () => parse('')`, amended 2026-12-16, #19535). A
string-literal member key after a receiver (`lib['parse']`) names the
owner; the same string as data (`other(['parse'])`) does not. A verified
import alias of the owner in the test (`parse: parseHeader`,
`parse as parseHeader`) names the owner too, whichever relation credited
the test (amended 2026-12-18, #19528); an alias of a same-named export from
another module, a member of that name on another object
(`other.parseHeader`) and any alias for a class-method owner do not. A
plain local is also read behind trailing `.then(onFulfilled)` calls
(exactly one argument, not a spread), which settle with the local's
rejection (`pending.then(v => v)`, amended 2026-12-18, #19528);
`.catch(..)`, a two-argument or spread `.then` and `.finally(..)` (whose
callback can throw or reject in its place) are not read. A binding that
continues below its declaration line names the owner when that line already
does (`const bad = () => parse('', {`). An unread
argument, a binding whose declaration line does not name the owner, and a
local the test writes again read `broad_error` /
weak. A test that never names the
owner (reach through a caller or an import alias) keeps its reading: this
guard does not follow calls. The next step says that the callback does not
call the owner only when the callback was read in full and every name it
uses is an import or a built-in global: a helper declared in the test or its
file (`const run = () => parse('')`) may still run the owner (amended
2026-12-22, #19535).

An exact error check also reads `broad_error` / weak when the changed line is
in a function that the owner only hands out (`return { setLimit, close }`) and
the checked expression does not run that function (#22675). An app object can
hand out many functions, and a test of an error in `app.close()` saw nothing of
one in `app.setLimit`, also when it calls `app.setLimit(1)` before. The checked
expression names the function itself or through locals of the test
(`const run = () => app.setLimit(-1)`, `const { setLimit: run } = app`). A
check that runs a helper declared outside the test (`low(app)`) or a member
with a computed name (`app[key]`) keeps the reading above, because it can
run any function. A method of the same name that the test
defines on its own object (`const other = { setLimit() { .. } }`) is another
function, unless that object takes the name from elsewhere. One that calls nothing (`error.message`)
does not say where its error came from: there it is enough that the test names
the function. The rule needs one declaration of the name, `function` or
`const`, and no other use in the owner than as a property of the same name. A
function the owner also calls, passes on or lists under another name can run
unnamed and keeps the reading above.

**Rule 9. Self-comparing matchers are not exact.** A `toBe`, `toEqual`
or `toStrictEqual` whose `expect` argument and matcher argument are the
same token sequence, ignoring whitespace outside string literals
(`expect(price(150)).toBe(price(150))`), reads `relational_check` /
weak. The matcher supplies no independent expected value: both sides
run the code under test, so a change that alters both alike passes. This
mirrors RIPR-SPEC-0238 rule 1. Implemented 2026-10-18 (#8713) for a
dynamic matcher argument — the expected side re-invokes the owner or
re-reads the same one-hop local; a literal-vs-literal self-comparison
stays strong at extraction and the observation guard refuses it credit.
Whitespace inside a string literal is significant, so
`expect("ab").toBe("a b")` is not self-comparing.

**Rule 9d. Both sides of an assertion are read through their bindings
(#20322, #20323).** A strong exact assertion reads `relational_check` / weak
when the test file binds its two sides so that it passes on both versions:

- *Same owner call.* After every name is replaced by the one value it is
  bound to, the actual and the expected side are the same expression and
  contain a call of the owner. `const first = fee(1); const second = fee(1);
  expect(second).toBe(first)` compares a call with itself. Names are followed
  through locals, module constants, a `let` with one write in a hook, a
  one-line helper of the test file, `[..].map((x) => fee(x))`, and the rows
  of `it.each(cases)` when `cases` is such a list. The owner must read
  nothing except its arguments on both versions: two calls of an owner that
  keeps a cache, a counter or a clock can differ, and comparing them is a
  real check.
- *A nearer written value.* The asserted name is declared more than once in
  the test, and the declaration the assertion reads holds a value the test
  wrote with literals (`const v = fee(10); for (const v of [2]) {
  expect(v).toBe(2) }`).

A name that is written twice, changed in place, bound by an import, or handed
to another call while it holds anything but a primitive is not followed, and
the assertion keeps its reading. So
does an expected side written with literals, a comparison between two
different calls (`expect(fee(2)).toBe(fee(1) + 1)`), and a nearest
declaration that holds the owner's result. The finding names the assertion
and the reason. Owner: `typescript/asserted_binding_guard.rs`.

The credit goes only when no other use of the owner in the tests may notice
the edit. Each use must be observed by an assertion ripr judges, dropped, or
held by a name whose own uses are all of these kinds. A helper that asserts, a
hook or condition that reads the result, a caller, and a test file ripr does
not judge keep the credit. So does a call that ripr cannot run to its end on
both versions (`x.a?.b` to `x.a.b` fails on the new one), and, for `toBe` and
`strictEqual`, a call that returns an array, an object or `NaN` on either
version. This rule only takes credit away. The older reading of tests in which
every assertion compares one call with another is a separate rule and does not
look at these other uses.

**Rule 9a. Partial-value equality is not exact (#11522).** A `toBe`,
`toEqual` or `toStrictEqual` reads `relational_check` / weak, not
`exact_value` / strong, when either (a) its matcher argument is a
top-level asymmetric matcher, a call chain rooted at an identifier named
`expect` (`expect.any(String)`, `expect.anything()`,
`expect.stringMatching(/B/)`, `expect.objectContaining({ a: 1 })`), or
(b) its asserted subject is a derived property of the value: any
`typeof <expr>` or the `.length` of a spread-free array literal
(`expect([f(100)]).toEqual([false])` stays strong). The matcher then
accepts a family of values, or observes a kind or constant size the
changed behavior need not move. Both checks are shape-only: they do not
test whether the expression names the changed owner, so
`expect(typeof owner(x)).toBe("boolean")` loses credit it could earn.
That is the deliberate fail-closed direction. The asymmetric-matcher
check does not restrict the namespace (`expect.soft` is also demoted); it
relies on rule 3, under which a non-runner `expect` yields no assertion
before this rule is reached. The demotion runs before the `.not` cap and
the `rejects` exact-error override, so neither re-raises it. Owner:
`expect_assertion_from_expression` in `typescript/oracle.rs`.

**Rule 9b. Equality on a boolean projection (#18871, #19028).** A test
that expects `get(x) > 0` to equal `true` passes for both 1 and 2. It
checks the sign and leaves the value open. The Jest/Vitest, Node, chai
and AVA equality readers apply this rule only to an `exact_value`
assertion. They keep the original operands and source offsets for the
rest of the analysis.

Read the parsed operands through parentheses and TypeScript wrappers.
On either side a bare identifier may name one earlier, direct `const`
initializer in the same test callback. Do not follow reassignable
bindings, another alias, or an outer binding inside a nested scope.
A fixed boolean may be written as `true`, `false`, a boolean matcher
such as `toBeTrue()`, or a series of `!` and `Boolean` conversions on a
literal with known truthiness. Thus `!0`, `!!1`, `Boolean(true)`,
`!false` and `true as boolean` all mean true here. A number or a string
alone remains a different expected value.

For a fixed boolean expectation, regrade these actual expressions.

- `Boolean(x)`, `!x`, `Number.isInteger`, `Number.isSafeInteger`,
  `Number.isFinite`, `Number.isNaN`, `Array.isArray`, `Object.hasOwn`,
  `isNaN` and `isFinite` read `smoke_only` / smoke. Recognize static
  member keys, optional calls and `window` or `globalThis` qualification.
  This is a shape rule. It assumes the named builtins and can also
  weaken a conversion of a boolean owner. A bare boolean owner call
  still keeps its grade, and RIPR-SPEC-0247 rule 5 gives the credit back
  to `!` on a call to an owner declared `boolean` (#21991).
- `String(x).startsWith(...)`, `String(x).includes(...)` and a regex
  literal's `test(...)` read smoke. A hit on an anchored plain literal
  regex such as `/^2$/` pins the complete string and keeps its grade; a
  miss rules out one string and reads `relational_check` / weak.
- `<`, `<=`, `>`, `>=`, `in` and `instanceof` read
  `relational_check` / weak. An expected true for `!=` or `!==` also
  reads weak, including presence checks against null or undefined.
  An expected false can pin the value, as in `(get(x) !== 2) === false`.
  Similarly, a miss on `new Set([get(x)]).has(2)` excludes one value
  and reads weak. A hit in a set built from a one-element array pins
  that value and keeps its grade; a hit among several elements, as in
  `new Set([get(x), 2]).has(2)` or `new Set([1, 2]).has(get(x))`, reads
  weak.
- An array literal's `some` or `every` inherits the grade of a direct,
  synchronous expression arrow checking a projection. An exact element
  comparison keeps its grade, except that `some` over several elements
  can hold through another one and reads weak. `some(Boolean)` and the
  other builtin predicates passed by name read smoke. A conditional with
  opposite fixed boolean arms checks its condition. An equality under
  negation, `Boolean` or this conditional keeps what the comparison says,
  with the required outcome turned around where the wrapper negates it:
  `!(get(x) === 2)` can discriminate 2, while `!(get(x) !== 4)` against
  `false` only rules 4 out.
  Comparisons joined under such a wrapper keep the grade when the required
  outcome needs all of them and each compares a plain call of the same function,
  with no call among its arguments, with a written number, string or `null`. A
  call of a built-in such as `String(..)` does not qualify: `Boolean(get(1) === 2
  && get(2) === 3)` against `true`, `!(get(1) !== 2 || get(2) !== 3)` against
  `true` (#21991). One clause of another form (`get(1) > 0 && n === 2`, `get(1)
  === get(1)`, `get(1).length === 2`), or an outcome one clause alone can give,
  reads smoke. So does a wrapped join held in a `const` of the test callback
  or returned by a `.some(..)` or `.every(..)` callback: the readings that
  withdraw a check passing on both versions do not follow it there. The same
  holds where the test file mentions `Boolean` in any way but `Boolean(..)` and
  `.filter(Boolean)`, since the name may then mean something else,
  and where the checked expression holds a cast or a type argument.
- Follow an already projected value through `&& true`, `|| false` and
  a comparison to another fixed boolean, accounting for polarity.
  In particular, `(get(x) === 2) !== false` still pins 2. Stop after
  eight nested projection steps. A second dynamic operand
  could carry independent exact evidence and keeps the current grade.
- A structural assertion on two singleton arrays or two single-property
  objects with the same static key compares the elements or values.
  Additional properties, spreads, computed keys and prototype setters
  can change what is checked, so preserve the grade. An admitted
  `.resolves` equality can read the argument of a direct
  `Promise.resolve(...)`. An unknown promise helper can change its value.

The `assert(<actual> === <literal>)` reader (#17786) applies the same
test and retains its smoke grade for a projection. Other comparisons,
including `get(x) === 2` and the non-boolean expected values in #17980,
keep their grade. `get(x) === 4` compared with `false` also keeps it:
whether that rules out one value or pins the old one depends on the
changed values, which rule 24 reads when both returns are literals. The shared reader is `demote_boolean_projection` in
`typescript/boolean_projection_guard.rs`, called by `typescript/oracle.rs`
and `typescript/assert_strict_equality.rs`.

**Rule 9c. A literal compared with an `async` owner's promise is not an exact
check (#21887).** `expect(load(50)).toBe("ok")` compares the promise, not the
value inside it, and fails on every version. An `exact_value` assertion with a
literal expected value is re-read as `relational_check` / weak when both hold:

1. the owner is declared `async`: a function, arrow, class method or a method
   of an exported object literal (`module.exports = {..}`). A method of a named
   object (`const api = {..}`) keeps its reading. A `Promise<..>` annotation alone does not count, and
   a decorated method is not read;
2. the asserted subject is one direct call of that owner through a proven
   binding, or a local bound once to that call, with no `await`, `.then(..)`,
   `.resolves` or `.rejects` before the comparison.

The rule covers `toBe`, `toEqual`, `toStrictEqual`, `node:assert`, AVA and
chai equality. A non-literal expected value may itself be a promise and keeps
its reading. The suggested shape for such an owner awaits the call in the
related test's own style (`expect(await load(50)).toBe(expected)`,
`assert.strictEqual(await load(50), expected)`). A test that compares a structure, or
part of one (`toEqual`, `toMatchObject`, `deepEqual`), gets a structural check
(`expect(await load(50)).toEqual(expected)`), because no object is identical to
a literal. A throw shape waits for
the rejection. A local that holds the promise is awaited too
(`expect(await p).toBe(expected)`). A local is left as written when everything the
test body writes to it is read as a plain value: an awaited expression, a
literal, or a combination or member of such values, a known string, number,
array or date method of one (`r.trim()`), or a plain global function of one
(`String(r)`, `JSON.stringify(r)`). An async iterator, any other
local (one that comes from an un-awaited helper, client method, constructor or
callback, or is never written in the test body), and any form with no known
awaited spelling get no complete packet.

Neither does a changed predicate in an owner that has a `throw` statement or a
`reject(..)` call on the changed line or after it, because the boundary call may
reject and then no value comparison can pass. The packet and the next step say
so, and ask for the rejection check instead. The exception is an owner whose only such throw stands
directly in the branch of the changed `if`, with no `else` and one strict
comparison (`n > 50`) as its condition, which is false at the boundary. A
rejection raised earlier in the owner, or by a function it calls, is not read;
the stop condition of an awaited shape covers it. `rejects.toThrow` still earns no credit (#13601).
Not covered: a snapshot of the promise. Owners: `pending_promise_guard.rs`
for the credit and `respell_awaited` in
`output/typescript_packet_projection/assertion_style.rs` for the shape.

### Other assertion tables

- Execution-context receiver (AVA, tape, node:test `t`): the table in
  RIPR-SPEC-0085. The receiver is the callback's first parameter whatever
  its name; no runner import is required. A method outside the table
  yields no assertion. In a test registered through a `test` or `it`
  bound to `node:test`, `t.assert.<method>(...)` on the callback's first
  parameter reads as legacy `node:assert` (RIPR-SPEC-0252 rule 1).
- A check that accepts one value only (#21212) reads `exact_value` / strong with
  that expected value, as `toBe(true)` and `toBe(null)` do: AVA `t.true(x)`
  / `t.false(x)` in a test registered through AVA's own `test` import, chai
  `assert.isTrue(x)`, `isFalse`, `isNull` and `isUndefined`,
  `expect(x).to.be.true`, `.false`, `.null` and `.undefined` without `.not`
  (chai and Vitest), and `toBeNull()` / `toBeUndefined()` in a file that
  registers no matchers, without `.not` or `.rejects`. A second argument is the
  failure message. A boolean projection (`t.true(x > 0)`, rule 9b), a
  comparison (`t.true(x === 1)`), values joined by `&&`, `||`, `??` or `?:`, a
  spread argument, and tape's `t.true`, which is an alias of `t.ok`, keep
  the reading they had. Such a check is withheld from a changed assignment or
  side effect on the way to the outcome (`expect(spy.calledOnce).to.be.true`
  passes for every argument of the changed call). On a changed `return` it is
  credited only when the old and new expression certainly give the tested
  literal input different values and one of them is the checked one: the
  return is the owner's first statement, or the result of a one-line arrow, and
  the test observes the whole result of the call, directly or through a local.
  On a changed condition the rules for boundaries decide, except that the check
  is withheld when the owner returns the checked value, or one that is not a
  literal, above the condition: the input may already have left there.
  An earlier `return`, a value the evaluator does not know or a member of the
  result leaves the check withheld, as before #21212
  (`one_value_check.rs`). Pinned by
  `crates/ripr/tests/typescript_single_value_check.rs`.
- A value written to an argument (#21457): the changed side-effect line is one
  call of `set`, `add`, `push` or `unshift` on a parameter, with arguments that
  run no code and read the same members on both sides (`u.address.city` can throw
  where `u.address?.city` did not, and then every check sees it). The test makes that argument as a plain `Map`,
  `Set` or array from literals and hands it only to the owner, and the owner
  otherwise only adds to it, each time as a statement of its own. The new value
  then stays in the container, so these exact checks are withheld: one that
  names neither the container, the owner, another import from the owner's
  module (it may call the owner) nor a local built from them; its
  `.size` or `.length` when the change adds as many values under the same key;
  one `get` or `has` call with a literal key that a `set` writes neither before
  nor after the change; and, for `push`, an element inside the literal the test
  started with. If any of these facts is not established, the reading stays as
  it was: `Headers` ignore the case of a key, and a class of the test may add a
  prefix to it or sum its values. A test file that imports a `Map` or `Set` of
  its own is not read; one that declares such a class itself is not noticed.
  Pinned by
  `crates/ripr/tests/typescript_unseen_write.rs`.
- A changed argument of a callback (#21920, #21921): the changed side-effect
  line is one call of a parameter, `p(...)`, `p?.(...)` or `p.m(...)`, and
  only its arguments change. An exact check of the test is withheld in two
  cases. First, every owner call of the test gives each changed argument the
  same value on both versions, as `f(0, cb)` does for `n * 2` and `n * 3`, and
  the change does nothing else to the function but add lines. Second, the
  check reads nothing that can hold the argument: `cb.mock.calls[0][1]` when
  the first argument changed, a captured second argument, a call count, or an
  expression that has nothing to do with the callback. The value is followed
  into a mock or into the parameter of a function the test wrote, and on into
  the names it is stored under. The reading stays as it was when the test uses
  a name that is not accounted for, when the old file does not have exactly
  one function of that name and kind, when the function returns or uses the
  parameter in another way, when the callback writes into an object it was
  handed or has a destructured parameter or a default that is not a literal,
  when another callback of the test reads what this one stored, or when
  another method of a handed object could read what this one kept. Two calls
  that both reach `cb.mock.calls[0][0]`, and a value taken from `calls` by
  destructuring, are known limits and keep their credit.
  Pinned by
  `crates/ripr/tests/typescript_callback_argument.rs`.
- AVA `t.snapshot(value)` or `t.snapshot(value, message)`, in a test
  registered through AVA's own `test` import where every mention of the
  receiver in the test body is a `t.method(...)` call, reads `snapshot` /
  medium with `typescript_snapshot_discriminator_unresolved`, as an
  unresolved `toMatchSnapshot()` does. The second argument is a label, not
  an expected value. AVA's stored `.snap` is a compressed binary file and is
  not read, so the reading is never strong, with or without snapshot files
  beside the test; RIPR-SPEC-0258 stays Jest and Vitest only. tape and uvu
  contexts have no such method and `node:test` spells it
  `t.assert.snapshot`, so there and with no argument the call yields no
  assertion. (Amended 2026-12-09, #17566.)
- Direct uvu tests (#11137 item 2a) can import named methods or a
  namespace from `uvu/assert`. The runner must be the named `test` import
  from `uvu`, with ordinary top-level `test(title, callback)` calls and a
  final `test.run()`. A missing run, an earlier run, a focused sibling or
  a generator callback withholds this credit. A flat file can import and
  bind a constant from a static member. The `is` assertion uses strict
  equality (`===`) and `equal` uses deep equality. Both are exact checks.
  Plain `ok` and `not` check truthiness and falsiness and carry smoke
  strength. An explicit strict equality in `ok` follows the existing
  equality rule. Shadowed imports and unknown methods do not qualify.
- A uvu suite registers like that `test` (#11137): `suite` is a named import
  from `uvu`, `const Dates = suite("Date")` stands at the top level, and
  `Dates("title", callback)` is a test when a later `Dates.run()` follows.
  Each collector of the file needs its own run after its last registration;
  one that lacks it withholds every suite and every `uvu/assert` credit in the
  file. The flat file can also hold functions and constants that evaluate
  without a call, as long as none of them, and no callback, names a collector.
  `only`, `skip`, hooks, a suite built in a loop and any other top-level
  statement leave the suites unread.
- ubq (#21703): `test` and `describe` imported from `ubqtest` register tests.
  Its assertions are read through a value import of its `assert`, under any
  local name. `equal` (`Object.is`) and `deepEqual` are `exact_value` /
  strong; `notEqual`, `match`, `matchOnly`, `contains`, `notContains`,
  `containsMatch`, `close` and the `greaterThan` / `lessThan` forms are
  `relational_check` / weak; the callable `assert(x)` is `smoke_only` / smoke;
  `throws` and `rejects` are `broad_error` / weak, except that an anchored
  regex or an object with a string `message` pins the error as rule 10 states.
  ubq tests that regex against `error.message`, never `String(error)`. Any
  other method, `assert.ok` (which always throws) and `assert.snapshot`
  included, yields no assertion. A test with no assertion fails in ubq, so its
  absence is never established. A `{ skip }` or `{ fails }` option written
  in the call, a direct call of the context's `skip`, and an assertion inside
  `passes(..)` give no credit; options held in a variable give no strong
  credit. A `skip` that another function calls is not seen.
  `spyOn(object, "name", impl)`, a later `spy.impl =` or `spy.next.push(..)`,
  and `stub(object, "name", value)` replace the method, anywhere in the test
  file; a replacement made in another file is not seen, as for other runners.
  When the file mentions `spyOn` or `stub` in a form that names no member
  (`spyOn as watch`, a computed key), any method or getter may be replaced.
  When the related test a finding shows is a ubq test, no other runner's
  verify command is offered for it.
- `node:assert` / chai `assert`: `strictEqual` and `deepStrictEqual` are
  `exact_value` / strong; `equal` is strong only under a strict module or
  the `strict` export, and is there the same check as `strictEqual`
  (#23538); `deepEqual` is strong unless the module is legacy
  `node:assert`; a loose `equal` / `deepEqual` against a literal coercion
  cannot reach is strong (RIPR-SPEC-0247 rule 2); the other equality forms and `match` are
  `relational_check` / weak; `ok`, chai `is*` and a callable `assert(x)`
  are `smoke_only` / smoke; `throws`, `doesNotThrow`, `rejects` and
  `doesNotReject` are `broad_error` / weak, except as rule 10 states. A binding shadowed in the test
  body, a callback parameter or an enclosing describe scope does not
  count.
- chai BDD: `equal`, `equals`, `eq`, `eql`, `eqls` are `exact_value` /
  strong, or `relational_check` / weak under `not`; `throw`, `throws` and
  `Throw` are `broad_error` / weak, except as rule 10 states; `include`,
  `match`, `above`, `below`, `least`, `most`, `lengthOf` and the like are
  `relational_check` / weak. The `empty` property also reads as relational:
  it observes emptiness of the receiver, leaving its element values and order
  open (#15342). The property terminals `true`, `false`, `ok`,
  `null`, `undefined` and `exist` are `smoke_only` / smoke. Any other
  chain word or terminal yields no assertion. A test whose only
  statement is `expect(owner(...)).to.be.a("number")` or the same chain
  with `an` and a string literal names
  `typescript_custom_matcher_unresolved` at that call. The test must use
  a parameterless arrow and the named `expect` import from Chai. The
  unresolved part is the terminal type check (#6594).

**Rule 10. A literal message check in chai or `node:assert` pins the
error.** Added 2026-10-05 after the TypeScript verdict corpus (#6686)
showed each shape catching every mutant of its line while ripr reported
an actionable `weakly_exposed`. These read `exact_error_variant` /
strong:

- chai BDD `throw`, `throws` or `Throw`, not under `not`, with exactly
  one argument that is a string literal (chai matches it as a substring
  of the message, as Jest matches `toThrow("...")`), exactly one argument
  that is a PascalCase class reference (as Jest's `toThrow(Class)`), or a
  class reference followed by a string literal (both must match). chai tests `instanceof`, so a class change credits only when both sides construct distinct built-in sibling classes (`TypeError`, `RangeError`, `SyntaxError`, `EvalError`, `URIError`, `ReferenceError`) and the check names one; a subclass, alias, user class or `Error` credits only through the message. A regex,
  an instance, a lowercase or computed reference, a non-literal message and
  a third argument stay broad. (Amended 2026-10-22, #9496: the class forms.)
- `node:assert` / `assert/strict` `match(value, regex)` whose regex is
  anchored with `^` and `$`, has no flags but `u` and no metacharacter
  between the anchors other than escapes. It matches one string, so it
  reads `exact_value` / strong exactly as `strictEqual(value, "text")`
  does. A wider regex, `doesNotMatch` and chai's `assert.match` stay
  `relational_check` / weak. (Amended 2026-10-22, #9496.)
- `node:assert` `throws` or `rejects` (not chai `assert`, whose
  signature differs) whose second argument is a regex literal anchored
  with `^` and `$`, with no unescaped `|` outside a character class and
  no repeated wildcard (`.`, a character class, an escaped class such as
  `\S`, or a group followed by `*`, `+` or `{`), an all-literal object
  whose top-level `message` is a string literal, or a built-in error
  instance `new <Class>("<literal>")` (`Error`, `TypeError`, `RangeError`,
  `SyntaxError`, `ReferenceError`, `EvalError`, `URIError`) with exactly
  one string-literal argument. `node:assert` compares an `Error` instance
  payload's `name` and `message` with deep strict equality, so the instance
  reads as `{ name: "<Class>", message: "<literal>" }`. A user class
  instance (its constructor may rewrite the message), an instance without
  a message or with a second argument stay broad. (Amended 2026-12-09,
  #17576: the instance form.)
- AVA `t.throws` or `t.throwsAsync` (the test callback's first parameter of
  a test registered through AVA's own `test` import, `import test from "ava"`
  or `import { test } from "ava"`; tape and uvu give `t.throws` a different
  expectation contract) whose second argument is an object holding exactly
  one plain `message` property with a string literal value (a duplicate
  key keeps the last value in JavaScript, so a second `message` is refused)
  and, optionally, one plain `instanceOf` property naming a PascalCase
  class (amended 2026-12-09, #17576).
  AVA compares `message` by equality, as `node:assert` does. The first
  argument must be a plain function for `t.throws` and an async function for
  `t.throwsAsync`, a `t.throwsAsync` credits only when awaited or returned to
  the runner (a bare call can outlive the test), and every mention of the receiver in the test body must be
  a `t.method(...)` call, so a shadowed receiver or a replaced matcher never
  credits. Any other field (`is`, `name`, `code`, `any`), an `instanceOf`
  without a `message`, a spread, a
  computed, shorthand or method `message`, a regex or non-literal `message`,
  a missing expectation, a promise argument and `t.notThrows` /
  `t.notThrowsAsync` stay `broad_error` / weak. (Amended 2026-10-26, #10400.)

For a weak error path with no named missing check, first review any related
error assertion (#21337). Exercise the changed line and check what reaches
the caller. A handler can turn a throw or awaited rejection into a return
value or another observable effect. A promise's `.catch(onRejected)` or
`.then(ok, onRejected)` can handle a rejection of the receiver. An error
thrown in the callback rejects the next promise. A local can receive that
promise at declaration or by direct assignment. A later write replaces it
and a block-local declaration can shadow it. Inside a `try` block,
`return await pending` lets the local `catch` handle an earlier promise's
rejection. Returning `pending` directly bypasses that handler. For an escaping error,
compare the changed property exactly (full message, code or constructor).
A Jest or Vitest string matcher can also match the old message. Check that
the assertion passes on the new version and fails on the old one. This
advice changes neither the class nor packet readiness (#22005).

Rule 4's message-only guard applies to all of them: on a message-only
change, a chai string (also the message of a chai class and message
check) must be a substring of exactly one of the old and new messages (as
rule 4 assembles them). A chai class and message check on `Error`, the
ancestor of every thrown class, credits only through its message. An object `message` must equal
exactly one of them; when rule 4 reads the message as text around
interpolation holes that both sides fill from the same expressions, the
object `message` credits when it can be the whole message of exactly one
side (as an anchored Jest regex does, #17576). An object or instance whose
class check (`name`, the instance class) names neither side's built-in
class fails on both versions and does not credit; so does an AVA
`instanceOf` naming a built-in class other than `Error` that neither side
throws. When the change keeps
the same thrown message on both sides (`new TypeError("x")` to `new
RangeError("x")`), only the class check can separate the versions: a
`name` or instance class credits when it names exactly one side's built-in
class, an AVA `instanceOf` credits only for a built-in sibling swap that
names one side (AVA tests `instanceof`), and a payload with no class check
does not credit (#17576). No other `throw` statement, `reject(...)` call, or may-throw helper call in
the owner may throw the message an object or instance pins: one that holds it as a literal, builds a
message from a template or a `+` concatenation that could form it, or holds
no literal at all (a forwarded error, a message read from a name, or an
argument passed through a call ripr cannot prove non-throwing) lets the
test pass on both versions without reaching the changed line, so it reads
`broad_error` / weak, as does an owner ripr cannot read (amended
2026-12-10, #18868; helper calls amended 2026-12-20, #18995; the built-in
error instance form is pinned by #18876). Another site is ruled out only when it throws a
primitive or a built-in error class and ripr reads every
argument as a literal, a number or a flat `+` chain: a user class or
factory may build any message from a literal argument, and an
argument that picks between alternatives or calls something
(`cond ? supplied : 'fallback'`, `supplied || 'fallback'`,
`format('fallback', supplied)`) may throw the pinned message whatever
unrelated literal it holds (amended 2026-12-12, #18868). A number is
compared only when it is plain decimal digits (`0x10` is the message
`16`), a following line that can only continue the expression belongs to
the site, and an owner that rebinds a built-in error class name (a
parameter or declaration named `Error`) is unread (amended 2026-12-13,
#18868). The changed throw is left out of the owner's other sites by
the changed file line when the owner source line is known; when several
throws share that line, the owner is unread for this guard (amended
2026-12-20, #19522). A parameter named `reject`, as in
`new Promise((resolve, reject) => ...)`, throws nothing and is not a site.
A `reject` handed on (`.catch(reject)`, `fail = reject`) is one, because it
forwards an error ripr cannot read (amended 2026-12-24, #19416). A name
counts as a parameter only when `=>` or the body `{` follows its list on
the same line: `g(reject)` before a block on the next line is a call
(amended 2026-12-26, #19416). After `function`, `function name` or `function name<T>` a list is
always one of parameters (amended 2026-12-28, #22004). An anchored regex credits only when ripr can match it as a plain literal
(no flags other than `u`, no metacharacters between the anchors other
than escapes) whose text equals `String(err)` on exactly one side.
`node:assert` tests the regex against `String(err)`: ripr knows it as
`Name: message` for a built-in error class (`Error`, `TypeError`,
`RangeError`, `SyntaxError`, `ReferenceError`, `EvalError`, `URIError`)
with a non-empty message, and as the value of a thrown primitive; a user
class may set any `name`, so it does not credit. Otherwise each reads
`broad_error` / weak. A
class argument, an unanchored regex, an identifier and a template literal
stay `broad_error` / weak, as do `doesNotThrow` and `doesNotReject`.

**Rule 20. A plain substring regex in `assert.throws` / `assert.rejects`
pins the error only when the change separates it (2026-10-22, #9496).** A
regex literal with no flags but `u` and no metacharacter or escape
(`/down/`) reads `exact_error_variant` / strong at extraction and passes
rule 4's guard in one of two cases. When both thrown messages are readable
(as `String(err)`, rule 10), the text must occur in exactly one of them.
When the old line only rethrows a local (`throw lastError;`), the new
`String(err)` is readable, does not contain the text, and the changed line
is the owner's only `throw` (no `reject`, no `new Promise`), so a test that
passes on the old code reaches it and fails on the edit. Both cases need the changed line to be the owner's only `throw` and the owner to call nothing but its own parameters (any member call or other function may throw the pinned text); otherwise the check reads `broad_error` / weak. Otherwise it reads
`broad_error` / weak. An anchored or wider regex follows rule 10.

### Aggregation

- The class reads the strongest assertion, over every oracle-eligible
  related test that observes an owner call, whose kind matches the seam
  family under RIPR-SPEC-0104. Ties keep the first one seen.
- Under RIPR-SPEC-0224, `related_tests[].oracle_kind` and
  `oracle_strength` describe the strongest assertion in the relevant
  family. Ties prefer the later source line. If none matches, the row
  reports an unknown oracle. A literal expectation can still fail the
  discrimination check below while the assertion itself remains strong.
- `oracle_confidence` is high for a strong oracle with a literal expected
  value, medium for any other strong or medium oracle, low for weak or
  smoke, and unknown otherwise. A single string message stored as an error
  payload counts as a literal for `toThrow`, `toThrowError`, their
  `rejects` forms and Chai `throw` (#6594). Class references, compound
  payloads and regular expressions keep their existing grades. A
  non-literal matcher argument (including a regex) adds `typescript_dynamic_assertion_unresolved` and does not
  change the class.
  (Amended 2026-10-30, #10682: the limitation is added only for an assertion
  in the changed seam's oracle family (RIPR-SPEC-0104
  `ts_oracle_kind_matches_seam`); a dynamic error-family expectation on a
  value or predicate seam, and the reverse, adds nothing, because it cannot
  hide that seam's discriminator. An all-literal array (`[]`, `[1, 'a', [2]]`)
  is a concrete expected value for deep-equality matchers only (AVA
  `deepEqual`; Jest `toEqual` / `toStrictEqual`), so those assertions read
  `typescript_oracle_confidence: high`; `toBe`, `toMatchObject`, AVA
  `is` / `strictEqual` / `equal` and arrays holding an identifier, call,
  spread, hole, object or `-x` stay dynamic. `typescript_table_case_unresolved`
  keeps its own unconditional rule. A pinned `[]` / all-zero-like array does not
  witness a field update, and an array expectation is a dead witness against
  scalar changed arms and scalar branch values.
  Amended (#11255): the Jest/Vitest matchers `toEqual`, `toStrictEqual` and
  `toMatchObject` also accept an all-literal object or array, nested to any
  depth, as a concrete expected value (`{ _: [], name: "John", admin: true }`,
  `{ a: { b: "c" } }`, `["~/a.jpg", "~b.jpg"]`, `[]`, `{}`). One identifier,
  call, spread, hole, computed or shorthand key, accessor, method, template
  literal, parenthesized or `as` expression, `__proto__` key or `-x` anywhere
  in the value keeps it dynamic; `toBe`, `toHaveProperty` and every other
  matcher, and AVA `deepEqual` arrays holding an object, are unchanged. An
  empty or all-zero-like container at every depth (`{}`, `{ list: [] }`) does
  not witness a field update, an object expectation is a dead witness against
  scalar branch values and scalar ternary arms like an array, and a container
  is not a rejection literal (`rejects.toEqual` earns no error-path credit).
  `toMatchObject` keeps its relational grade unless RIPR-SPEC-0250 credits a
  flat object; a nested or array expectation only removes the dynamic limit.)

### Reach

For direct calls in a test, reach and observation use the runtime identifier
of the callee (#19168). Parentheses, `as`, `satisfies`, non-null assertions
and angle-bracket type assertions around that identifier leave the call
unchanged. For example, `expect((f as T)(1)).toBe(3)` observes the same
result as `expect(f(1)).toBe(3)`. Binding, shadowing and independent
observation checks still apply. This rule does not select a callee from
a conditional, sequence, assignment or member access. Passing `f` as an
argument or casting it without a call gives no direct call of `f`.
File checks match the original registration. Rounding checks read arguments
from the execution view after that match (RIPR-SPEC-0248 rule 2).

Setup-derived receiver identity requires a known hook callable at the registration
call. Parsed assignment, update, destructuring and loop targets affect subsequent
registrations of that binding, including properties of known global roots.
A local root can alias the actual global object: only a `const` binding to an
empty object literal in that lexical frame proves a disjoint root here. Parameters,
mutable bindings and other initializers keep possible ambient writes; nonempty
literals may contain forwarding setters and remain unresolved.
Parameter-default effects resolve in the parameter/outer environment before
body-local declarations or empty-object proofs become visible. A default value
does not itself prove a parameter's object identity; uncertain effects stay
conservative without a parameter-value evaluator.
All suite-call arguments are evaluated before its synchronous callback, including
that callback's parameter defaults and body. A later write cannot revoke an
already registered callback. A separate lexical binding or ambient property does
not rebind an imported identifier; direct runner imports retain that identity.
Mocha's named `before` and `beforeEach` exports additionally look up their ambient
hook at invocation, so preceding or argument-time ambient writes withhold their
setup evidence too.
An unreadable computed global target withholds affected ambient hook identities.
Only ordinary statements and admitted synchronous suite callbacks have ordered
registration facts. Helper bodies, conditional/repeated registration order and
restoration remain conservative. Self-referencing callbacks and hook-binding
writes during argument evaluation keep unknown registration facts. Comments,
strings, regexes and an ordinary
object's same-named property are not hook-binding writes. Per-call identity is
shared with Mocha setup-body admission. Existing duplicate-hook/race summaries,
receiver rebinding and scope resolution retain their independent limits; filtering
an ineligible hook cannot erase those summaries or add oracle credit.

A receiver built in a setup hook keeps its identity while the test file only reads
it (#22386). Handing it to a call (`start(users)`), a member read in any spelling
(`users['repo']`, `(users as any).repo`), a word in a string and an object key of
that name are reads; a key inside a call named `extend` may be a fixture and is a
declaration. The receiver is withheld when the syntax tree shows another
declaration or parameter of the name, a write to it that is not the recorded hook
write, a write to one of its members by a key that is not written out
(`users[key] = fake`), a write through its class or prototype, or a listed call that
may put methods on it: a call named like a mutating call of `Object`, `Reflect` or
lodash (`assign`, `set`, `merge`), whatever object it is called on, any call on the
lodash, Sinon or testdouble object, ts-mockito's `spy(users)`,
`spyOnAllFunctions(users)`, and `spyOn(users, name)`. A write to one named member, or
a spy on one, withholds only the tests of that member, also when the any-name marker
hides the file's names. So does a call or `new` of any other function whose first
argument is the receiver and whose second is the member's name as a plain string
(`s(users, 'save')`) or an object literal that gives the member a value other than a
literal (`patch(users, { save: fake })`), unless it is one that only reads, such as
`expect`, `get`, `hasOwn` or `toHaveBeenCalledWith`. These withhold only the tests
whose text has the receiver's name, in a comment or string as well. A bracket write whose object has no name
(`vi.mocked(users)['save'] = fake`) counts for every receiver that the test mentions.
A written member is not reached through another method of the class either.
A function that replaces methods on an object it is handed in any other form is not
read, the same as for a receiver built in the test body.

Candidates come from the first non-empty tier:

1. **Owner-call relations**, over all tests with no package filter:
   - module function: `ModuleValueReference`, the owner name inside an
     `expect(...)` actual, same file or through an import of the owner
     module;
   - method: `ReceiverOwnerCall`, a receiver bound by `new Class(...)` in
     the body or in describe or `beforeEach` scope, a getter read (on such a
     receiver, or straight off `new Class(...)`, as in `expect(new
     Cart(100).total)`, since #16353; like the inline call, a parenthesized
     `(new Cart(100)).total` is not read; a balanced type-only argument list as in
     `new Cart<T>(...)` is skipped like `new Cart(...)`, since #18093), or
     a constructor call;
   - static method: `ClassMethodCall` through the class name or an import;
   - function, arrow or component, in order: an owner-module mock or a
     spy fabrication blocks every relation; then `DirectOwnerCall` (a
     call boundary, not shadowed, with a declaration anchor; a body-local
     `const { owner } = await import("<owner module>")` anchors like a
     `require` of it when the owner is a plain named top-level export, since
     #6940, and any other dynamic-import shape stays unknown);
     `ImportAliasOwnerCall` (`import { owner as local }` and `local(`);
     `ImportedOwnerCall` (a named or namespace import, a default import
     only when the owner is the default export, or
     `const m = await import("<owner module>")` with `m.owner(`). A `let`
     of the test file reads as such an import when every write of it is the
     same literal `await import(..)`, in a hook or elsewhere: `{ owner } =`,
     `m =`, or `owner = (await import(..)).owner`; another write or a second
     binding of the name leaves it unlinked (#21253); and
     `ReExportChainFollowed` (RIPR-SPEC-0095, at most 4 hops; since #6940
     a body-local `const { owner } = require("<barrel>")` follows the chain
     like a named import of the barrel when the destructure binds the
     owner's own name and the initializer is exactly one literal
     `require(...)`, and the owner-path disposition then no longer calls it
     an unrelated destructure).
2. **Module-entry relations** when tier 1 is empty, package-filtered. For
   an instance method this tier also holds the sibling methods of the same
   class that reach it through at most 3 `this.method(...)` calls (#8567):
   a test that calls such a sibling on a receiver it built relates through
   `ModuleEntryCall`, which reads `weakly_exposed` at most and discloses the
   reach as "only through same-class callers". The call graph is
   syntax-only and fail-closed: a caller whose body declares a nested
   `function` or `class` or an object/class method shorthand (keywords inside
   strings, templates and comments do not count), a name defined twice in the
   class, a name some method assigns, deletes or defines on `this`, a name an
   instance field of the class defines (a computed field defines any name),
   an arrow, parameter defaults included, that is not an unannotated,
   non-async first argument of a synchronous array method
   (`forEach`, `map`, `filter`, `reduce`, `some`, `every`, `find`, `sort` and
   their kin; `map`'s `thisArg` is a stored value; `const later = () => this.helper()`,
   `const later = (k = this.helper()) => k`, an array element, a logical
   operand, a stored callback, and a deferred callee such as `setTimeout`,
   an event listener, `subscribe` or `then` are created or run later; an
   async callback runs past its first `await` later, and an arrow with a
   return type annotation is never read as a synchronous callback; an
   annotation the scan cannot bound, a function or conditional type, drops
   the caller), the body
   of a nested `function`, parameter defaults included (a call the method makes
   outside it still counts; a
   function whose parameters are followed by a return type annotation, or a
   nested `class`, drops the method), a generator function or method (neither
   caller nor callee; calling it advances no body code, #16249; a factory's
   returned generator gives its product no edge either and its body
   counts as none of the factory's own calls, and a named CommonJS
   export binds its module binding, never the inline whole-export function that
   shares its name), a class name
   the file declares more than once, decorated methods, methods of a decorated
   class and static methods contribute no edge. A literal bracket write to
   `this` or a named key in an object literal copied by `Object.assign(this, ...)`
   can replace either endpoint. A read through brackets or a copy from
   `this` to another target keeps the edge (#9942).
   A test that replaces the changed method or a method on the chain
   (a fabricating `spyOn`, including one in a hook in that file, an assignment
   on any receiver, `delete` on a prototype, `defineProperty`; the gate does not track which object a
   receiver names, so an assignment on an unrelated object withholds too) is not related through the chain; a bare
   call-through spy is. The relation stays weak and never reads `exposed`.
   A module-level non-function `const` (regex, string, symbol, lookup object
   or array; #13592) is a node of the same graph: an exported function, or a
   same-module helper it calls within 3 hops, reaches it when every mention of
   the name in the reading function is a read-only use (`X.test(`, `X.exec(`,
   `X.source`, `X[key]`, `obj[X]`, the first argument of `replace`,
   `replaceAll`, `match`, `matchAll`, `split`, `search`, `includes` and kin, a
   bare interpolation `${X}` of an untagged template literal, or an operand of
   a binary `+`; #12950).
   A parameter, local, destructured or callback binding of the name, an
   alias, a spread, a shorthand property, a returned or passed-along value,
   an assignment, update or mutating method call (`X.lastIndex = 0`,
   `X.push(`) in the reader, or any assignment, update, `delete`,
   destructuring-assignment target, `Reflect.set`/`Reflect.deleteProperty`/
   `Reflect.defineProperty`/`Object.defineProperty`/`Object.assign` first
   argument, or a navigated call result (`X.get(k).p = 1`) of the name
   anywhere in the module leaves no value-read edge. Module-wide, every mention of the
   name outside its own declaration must itself be an allowlisted read, so a
   module-level alias, a value passed to another function and `export { X }`
   also leave no value-read edge, and an `export const` value is never followed because
   another module may mutate it, except an `export const` whose initializer is
   a primitive literal (string, number, bigint, boolean, `null`, or a template
   without interpolation), which holds no state to mutate and cannot be
   reassigned through an import (#12950). A `let` or `var` value is followed
   under the same module-wide scan, so any later write of it, including a
   second `var` declaration, leaves no edge (#17783). A tagged template
   (``tag`${X}` ``), `X += s`, `X++` and a bare `return X` are not reads.
   An exported, non-call-built `const` that is not followed is a closure
   target at most (#18431). So is a module-private, non-call-built value that
   a same-module node references in a form this read-only list refuses
   (#18675): an alias such as `const s = opts ?? DEFAULT`, a default
   parameter, a cast (`(X as T).includes(c)`), a passed-along or returned
   value, or a reader of a value the module mutates. Its readers reach it as
   closure entries only, so the change reads `static_unknown` with their
   tests related, never `exposed` or `weakly_exposed`. A name the module
   also exports another way (an exported primitive above, an export list or
   `export default`), a module that runs dynamic code, and a bare rebinding of the name anywhere in the module add no such
   entry, and a value read this way by more than the per-owner closure-entry
   cap may still read `no_static_path`.
   Limits: any other exported value, a value mutated
   through an alias held by another module, and a keyword-prefixed index
   (`const[X]`, `for (const[X] of ...)`, which is a pattern, not a read) are
   not read edges; the scan is textual, so a mutation hidden behind dynamic
   property names or `eval` is not seen, and an inner object bound to a local
   inside the module (`const x = X.inner; x.a = 2`) can still be mutated
   while plain member reads of `X` keep their edge. The resulting relation
   is advisory (`static_unknown` or non-actionable `weakly_exposed`), so this
   limit can hide a gap but cannot produce a repair start. Fail-closed misses
   (no value-read edge; a closure entry since #18675): a computed-key write `o[X] = v` elsewhere in the module, a
   chained call result (`X.map(f).join(...)`, `X.filter(g).length`),
   optional-chained call results and a template interpolation that is more
   than the bare name and not a `+` operand (`${f(X)}`, `${X.length}` is a
   member read and keeps its edge; `${X + 1}` keeps its edge as a `+`
   concatenation operand).
   The relation is the same `ModuleEntryCall` and keeps all its limits: no
   direct test of the value, never `exposed`, and a test that never calls a
   reading function stays `no_static_path`. Reach through a factory const's
   bare-call edges does not extend to its own `ModuleFunction` owner.
   Module-const (`ModuleFunction` value) reach through a value node stays
   same-module only, and an exported value is not followed as a value node
   (its readers, here or in an importing module, can be closure entries; see
   below).
   **Exported value readers (#18431).** An exported module value is still
   never a followable node, but one that is not call-built and that a
   same-module node references (in its body or a default parameter,
   `small = SMALL` or `{ small = SMALL } = options`) is a closure target:
   its readers reach it as closure entries, so a change to it reads
   `static_unknown` with the readers' tests related, never `exposed` or
   `weakly_exposed`. A mutation through the value or an alias
   (`SMALL.add(x)`, `const s = SMALL`) keeps that reading unknown; a bare
   rebinding of the name anywhere in the module (`SMALL = ...` on a
   same-named binding) removes the edge, failing closed to
   `no_static_path`. Type-only, string and comment mentions add no edge.
   **Built values and function references (#15928).** Two more forms are
   edges of the same graph, under the same hop bound and the same limits.
   `new X(...)` is a read of a module-level `const X`: constructing an
   instance binds nothing to the name. A `const` built by an immediately
   invoked function with no arguments (`const X = (function () { class X
   { ... } return X; })()`, or the arrow form; not `async`, not a generator)
   also calls what that function's text bare-calls, methods of a class it
   declares included, because the owner is the whole `const`: an exported
   entry that constructs the class reaches the module functions the class's
   code calls. The entry reaches the value only from code that runs when it
   runs, under the same header and nesting rule as the class constructions
   below: a read inside a stored or deferred arrow (`const later = () => new
   X().m()`, `setTimeout(() => ...)`) is no edge. An expression-bodied
   arrow runs its whole expression when it is the entry itself or the
   function a factory product returns (`export const f = (x) => new
   X().m(x)`, `export const f = make()` where `make` returns that arrow),
   so it keeps the edge; the factory itself, which only makes the arrow,
   does not. When the building function declares the binding's own name,
   mentions of the name inside it are the inner binding and are left out of
   the module-wide scan; every mention outside it must be an allowlisted read
   and, when the building function's parsed body holds any block or arrow
   (a class, a method, a nested function or a block statement whose code
   may run later), a construction that goes straight into a member call,
   `new X(...).member(` (not `constructor`, `valueOf`, `toString`,
   `toLocaleString` or `__proto__`), with no text outside it,
   literals and comments included, naming `prototype`, `__proto__`,
   `constructor`, `getPrototypeOf`, `setPrototypeOf` or `Reflect`, and no
   `this` in the body other than `this.x`, `this?.x`, `this[...]`, a call
   `this.x(` of a member the body declares (`this.valueOf()` hands the
   instance back), or the receiver of `NAME.call(` / `NAME.apply(` where the
   body binds `NAME` from `this[...]` or a member it declares
   (`const h = this["$" + t]; h.call(this, v)`)
   (an allowlisted read such as
   `patch(X.prototype)`, a kept instance, `new X()["__proto__"]`, or a method
   that returns `this` or hands it to other code, could replace a method
   every later instance runs). A top-level name the building function also declares as
   a member (`compare(a, b) { ... }`) is no edge, and neither is a call
   followed by `:` (a conditional arm reads like a return type). A function
   passed by reference as the whole first argument of a synchronous array
   callback method (`keys.sort(compare)`, `values.reduce(add, 0)`) is a call
   of it when the function is declared in this module, the module never
   reassigns it, and the reference is code, not a comment or a literal; an imported binding passed by reference
   is no edge, so cross-module reach stays bare calls only. An explicit type
   argument list and whitespace before the argument list are read through
   (`new Box<string>()`, `new Box ()`, `values.map<string>(format)`); `new
   Box` with no argument list is not a construction here. Any other mention of the name in the enclosing function (stored,
   an array element, a later argument, an argument of a bare call,
   `setTimeout`, `then`, an event listener) leaves no call edge; the
   closure edges below may still read it as value-passing reach. Limits: the
   class is one node, so a method no entry calls is reached with the rest of
   the class, and so is a function only a method the building function itself
   replaces calls (static text reach, as for the bare-call graph); a
   member reached through a computed `this[...]` is trusted not to hand the
   instance back, and a prototype key built at run time
   (`o["__pro" + "to__"]`) is not seen; every guard reads the shared
   literal and comment mask, so text that desynchronizes it is a limit of all
   masked checks. The mask reads a quote after a member modifier word (`async`,
   `public`, `private`, `protected`, `readonly`, `override`, `accessor`,
   `abstract`, `declare`) as a key string, and a `/` right after the `)` that
   closes an `if`, `while`, `for` or `with` head as a regex (a `/` after any
   other `)` stays division) (#16244); the receiver of the array method is not typed.
   **Methods of a module-private class (#15928).** A top-level `class X`
   declaration that is not exported has one node per plain instance method,
   `X.method`, in the same graph under the same hop bound. A function or
   method reaches `X.method` by `new X(...).method(` written as one
   expression in code that runs when it runs (not inside a nested function,
   or an arrow, parameter defaults included, other than an unannotated,
   non-async synchronous array callback, such as
   `const later = () => new X().m()`, `const later = (v = new X().m()) => v`
   or `setTimeout(() => ...)`; a generator function or method, whose body
   runs only when its iterator is advanced, reaches no class or built value
   (#16249); a function
   whose header is not `(params) [: Type] [=>] {` gives no construction
   edge, except an arrow `(params) [: Type] => expression` whose
   expression holds no nested function, class or block, which runs it
   all), when every
   mention of `X` in that function is a construction.
   `X.method` calls what its text bare-calls, the sibling methods it calls
   as `this.other(` (or hands by reference to a synchronous array callback),
   and the methods it runs on a class it constructs the same way. A method
   owner then carries the exported entries that reach its node, and so does
   a module function only such a method calls. Fail-closed: the class has no
   `extends`, no decorator (on the class, a member or a parameter: any `@`
   in the class's code, outside comments and literals, refuses it; a JSDoc
   `@param` does not), no computed member and no `return` in a constructor
   spelled `constructor` or `"constructor"`, no `this.m` of a method other
   than a direct call (`this.m(`, `this.m?.(`, `this.m<T>(`) or an argument
   of a call whose `(` follows a callee name, not a keyword or `)`
   (`.sort(this.m)`), since any other spelling may be an assignment target
   that replaces it (`[this.m] = ...`, `({ k: this.m } = ...)`,
   `for (this.m of ...)`, `(this.m as T) = f`, `this.m! = f`,
   `(this.m) = f`, `if (c) (this.m) &&= f`); its name is declared once
   in the file and every other mention outside the declaration is a
   construction `new X(...)` (a property of the same name `o.X`, which
   text cannot tell from the binding after `1.` and a line break, an alias,
   a read such as `X.prototype` even
   when nothing writes through it, a type position, a re-export, a subclass,
   a prototype write or any other mention refuses the whole class); the class text uses `this` only
   as a plain access `this.name` / `this?.name` / `this.#name` to a member
   the class body declares or a field it assigns as `this.name = ...`, calls
   `this.name(...)` only for an instance method the class declares that no
   field, accessor or quoted key shares the name of and that nothing in the
   module reassigns (a field
   or getter may hold `Object.prototype.valueOf`, which returns the
   instance; any other member must be followed by a separator or operator
   that cannot call it, so `(this.f)()`, `this.f!()`, `this.f<T>()` and a
   comment before `(` refuse the class), has no static member or static
   block (whose `this` is the class), and never uses `super` or
   `new.target` (`Object.assign(this, o)`,
   `this[key] = f`, `(this as any).name`, `const self = this`, an inherited
   member such as `this.constructor`, `this.__proto__`, `this.valueOf()` or
   `this.__defineGetter__`, a static block's `this.prototype`,
   `super.valueOf()` or `new.target.prototype` refuses every method, since
   any of them can replace a method on the instance the entry calls; the
   class text is not masked, so a `this` in a comment, a string or a type
   position is scanned like code and may refuse the class, and a member name
   spelled with a unicode escape refuses it); every `new X(...)` in the
   module is the direct receiver of a call to one of its methods,
   `new X(...).method(` (a kept, passed or inspected instance, such as
   `Object.getPrototypeOf(new X())`, refuses the class); a method is a node only when
   no other member of the class has its name (a field, an accessor, a
   static, or a member whose key is the same name quoted, `"write" = ...`),
   it is not a generator, nothing in the module assigns a member of that
   name on any receiver, and no literal bracket key of that name
   (`["write"]`) appears anywhere in the module, even as a read. Limits: an instance kept in a
   variable (`const s = new X(); s.method()`) refuses the whole class, and neither
   is a class expression, a static method, an accessor or a constructor body.
   A module whose code (outside comments and literals) names `eval` or
   `Function` (other than `Function.prototype.toString.call(`, which only
   reads a function's source), or holds a `\` (an identifier spelled with a unicode escape),
   follows no module value, built value or class, since either can write one
   under a spelling the scan cannot see; and a mention after `.` reads as
   another binding only when the `.` does not follow a digit, which may end a
   numeric literal before a line break (`1.\nX.prototype.m = f`).
   **Members of an exported class (#17560).** The constructor, each plain
   instance method and each getter of an `export class X` or
   `export default class X` declaration is an exported entry `X::member` of
   the same graph: it calls what its text bare-calls, the methods it runs on
   a module-private class it constructs, and the imported bindings it
   bare-calls, under the same hop bound. Its stand-in is the class member
   itself, so a test relates only when it constructs `X` (constructor), calls
   the method on a receiver it built, or reads the getter, through the
   receiver relation and its import, shadow, mock and replacement gates; a
   test that fabricates the class or the member with a `spyOn` replacement
   is not related through it. The finding names the entry `X.member`. Over an
   import the chain ends at the member: a class member is no binding another
   module imports. Fail-closed: the class is named, not `abstract` or
   `declare`, has no decorator and no `@` in its code, and the module never
   reassigns its name; a member is an entry only when it is non-static and
   not computed, has a body, is not a generator, its plain identifier key is
   shared by no other member of the class (quoted keys included), and, for a
   method or getter, the class never rebinds it on `this`, the module never
   assigns a member of that name on any receiver and never names it as a
   literal bracket key. An `extends` clause does not refuse the class: the
   test runs the member this class declares, the premise of the direct
   method-owner relation. Limits: a static method, a setter, a field arrow,
   a `#private` method, a member reached only through `this.other(...)`, an
   anonymous default class and a class exported by a separate
   `export { X }` add no entry.
   **Cross-module continuation (#13592).** The same chain continues across an
   import: an exported function of module X that bare-calls a binding it
   imported from module Y reaches the owner Y declares (or the owner Y's own
   exports reach). The import must resolve through the existing
   `ReExportIndex` identity (relative or aliased specifier, named, renamed or
   default binding, bounded re-export barrels, rename exports) to the stand-in
   owner's own declaration; a namespace import, an unresolved specifier, an
   ambiguous `export *` or an over-deep barrel adds no edge. The importing
   function must bare-call the binding with every mention of the name in its
   scope a bare call, so a parameter, local or inner function of that name, an
   alias (`const f = helper`), `helper.call(...)`, a value pass, a reassignment
   and a name that is only mentioned (module level, string, comment) all add no
   edge. The whole chain (X's calls to the call site, the import, and Y's calls
   to the owner) is at most 3 call edges, counted once across modules, and
   chains through further importers within the same total. A test in another
   workspace package can reach the owner through that resolved caller when its
   own import and call identify the caller. Sharing a package, filename or
   function name alone supplies no such edge (#12955). A test that mocks
   any module the chain imports through (the helper module, a barrel, the
   importer), or fabricates any binding on it with a `spyOn` replacement, is
   not related through it; the owner-module mock gate still covers the
   importer's own module. Like every entry it is admitted only when no test
   calls the owner itself. Reach that exists only through such cross-module
   entries reads `static_unknown` whatever the oracle (a weak oracle is not an
   actionable gap here, unlike a same-module entry), is never `exposed`, and
   starts no repair; the missing-evidence line says "only through cross-module
   callers". The difference from a same-module entry is deliberate: a
   same-module entry with a weak or absent oracle reads `weakly_exposed`, but
   a cross-module entry with the same oracle reads `static_unknown`, because
   the assertion sits two modules away from the changed code and a
   strengthened assertion there is not shown to reach it. Like the same-module
   chain, the reach contract is text-level: a bare call to the helper inside
   dead code, or inside a nested function or callback the importing export
   never invokes, still counts as an edge and can credit `static_unknown`
   (never `exposed`). Fan-in is capped: when more than 32 exports of other
   modules call one owner (`MAX_CROSS_MODULE_ENTRIES`), none of them is
   followed, so the per-test relation scan never grows with the importer
   count. An owner that some other relation reaches keeps that reading. An
   owner left with no relation reads `static_unknown`, not `no_static_path`:
   reach, observe and discriminate are unknown, the first missing line says
   reach through more than 32 importers was not checked, and the
   discriminate summary and next step say so and offer no repair packet (an
   empty relation set past the limit is not the confident negative). Its stop
   reason is unmodeled transitive reach, not an assertion in an unresolved
   callback (#18376). The limit is carried on every changed-line path, deleted lines included. When
   some related tests reach the owner through same-module callers and others
   through other modules' exports, the text names both ("same-module or
   cross-module callers"); the class follows the same-module rule because not
   every test's reach is cross-module. Each related test records the entries
   it reaches once, so per-line classification does not rescan them. The importer's calls ride in the per-file export facts
   (file-fact schema 8), so resolution never re-parses an importer, and run
   only for owners of changed files.
   **CommonJS bindings on the chain (#20609).** A `require()` binding carries
   the chain like an import: `const parse = require('./parse')`, `const {
   parse } = require('./parse')` (also renamed) and `const parse =
   require('./parse').parse`, called bare from a CommonJS or ES export of the
   importing module. A whole `require()` value, or a default import of a
   CommonJS module, reaches the owner only when rule 19 proved the function is
   that module's whole export; a named binding reaches it only when the module
   writes that export name exactly once and binds it to the same-named
   function. A CommonJS barrel (`module.exports = require('./parse')`,
   `module.exports = { parse: require('./parse') }`) is followed through the
   same bounded re-export edges. The importing module's own whole export is an
   entry only when rule 19 proved it. No edge comes from a binding the file
   writes again, a parameter or local of the same name, the binding passed as
   a value, a file that binds its own `require`, a whole `require()` of an ES
   module or of a module that writes `exports.default`, a module whose
   whole-export gate refuses, or a module path two files share. An export
   under another name than the function's (`module.exports = { run: parse }`)
   is not followed. The three-edge bound, the fan-in cap, the mock and spy
   refusals and the `static_unknown` ceiling are unchanged.
   **Functions attached to a function (#20960).** `fn.member = (...) => ...`
   (or a function expression) at the top level, on a function this module
   declares, is a node of the same graph, and `fn.member(...)` is an edge to
   it, so `export const match = (glob) => match.makeRe(glob)` with
   `match.makeRe = (glob) => parse(glob)` reaches `parse` in two edges. The
   property must be written exactly once in the module and never deleted; the
   module may use `fn` only by calling it, naming its properties and exporting
   it (`Object.assign(fn, x)`, `patch(fn)` and `fn[key] = x` could replace the
   property), and never assigns it again; the calling function must not bind
   the name itself. A mention that names a property of a function
   (`parse.fast(input)`) no longer hides a bare call of it in the same scope.
   The hop bounds and the ceiling of an entry relation are unchanged.
   **Unmentioned collection member (#18940).** When the owner reached only
   through callers is a module-level `const` array or `Set` literal opened
   on its first row (`const reserved = new Set([`) and only closed on its
   last (`]`, `])`, an optional `as const`), every row between is one
   quoted string member, the code of its file tests membership on it
   (`reserved.has(` or `reserved.includes(`, comments and strings masked),
   and the changed row is one quoted member (as is its old text, when there
   is one), the missing line also names each added or removed member that
   no indexed source spells as a string literal outside the collection's
   own rows: "No indexed source spells the changed member `throw` as a
   string literal outside this collection, so no test appears to pass it;
   unless one builds it another way, add a case that passes it to a caller
   of `reserved` (`safeName`)." This is a text fact about the indexed
   TypeScript and JavaScript sources, and the sentence carries its own
   limit: a test that builds the member another way (an object key, a table
   in a file the adapter does not index) is not seen. It never moves the
   class, and a member a test does spell is not thereby observed. Nothing is
   named when a source was refused by a read limit or could not be read,
   when workspace discovery stopped at its limit, passed over a symlink
   or junction, or could not list a directory or read one of its entries,
   when the removed row was the collection's last (its line
   is then the closing row), when the member is spelled elsewhere in the collection's own file (an
   in-source test), when a row holds an escape, a second token, a comment,
   a nested literal or a spread, when the literal's tail transforms it
   (`].map(...)`), for an unchanged member, a class member, or a collection
   built by a call. The collection is read once per owner and run; a removed
   member is no longer in it, so at most 16 removed members per owner are
   read by their own pass and later ones are not named. On knitwork's
   `reservedNames` (Stryker 9.6.1) the line names a member on 43 mutants,
   all of which the tests let through, and on no mutant the tests caught.
   **Tested callers (#21048).** Tests that call the owner itself decide its
   reading, and entry reach adds no credit beside them. It does limit what
   may be said against them. Some rules withdraw the credit of the owner's
   own tests because those pass on both versions of the edit: the rule for a
   returned expression whose literal inputs give one value, the rule for a
   returned literal that every assertion already expects (#18936), and every
   rule that runs after the ladder. Such a rule sees only the owner's own tests.
   When a test with an assertion also reaches the owner through an entry
   (the owner's test asserts `f(0)`, another asserts `g(5)`, and `g` returns
   `f(n) + 1`), the finding reads `static_unknown` instead of
   `weakly_exposed`: observe and discriminate are unknown, the first missing
   line names the callers and keeps the rule's own text, and no repair is
   offered. This is the reading the owner has when the caller's test is the
   only one. It does not stay `exposed`, because the caller's test may miss
   the edit too. A caller no test calls changes nothing, and neither does a
   test that mocks the owner's module or a test whose assertions name
   nothing (`g(5); expect(1 + 1).toBe(2)`). An assertion that names a value
   other than the call's result still counts, because the call may have
   changed it (`g(5); expect(totals.sum).toBe(11)`). A constant has readers
   and no callers: `expect(GREETING).toBe('hi')` after an edit to `'hi'` keeps
   its gap and the remedy that names the value. An owner past the
   fan-in cap reads the same way, because the tests of its callers were not
   looked at.
   **Exported namespace functions (#18443).** A directly exported concrete
   function in a top-level runtime TypeScript namespace owns its body as
   `Namespace.member`. An ordinary named import, including a renamed import
   or resolved barrel, can call that member. Its bare calls to imported helpers
   use the same bounded cross-module rules above. Function overloads and
   erased type declarations can coexist with the implementation. Ambient,
   nested, private, duplicate and runtime-merged declarations supply no entry.
   An ordinary call to a generator leaves its body dormant. A function that
   reads `this` in its body or a parameter default can expose the namespace.
   The namespace object must retain its identity in the declaring and test
   modules. A static member read into a variable or argument preserves it,
   while a write, a computed member, a use of the object as a value or an
   inherited member refuses it. A shadowed receiver cannot establish a call.
   **Closure continuation (#13592).** The same-module graph also records
   closure edges: a reference to another top-level declaration that is not a
   recorded bare call, read from the AST of the declaration's code (a
   function with its nested callbacks, or the whole initializer of a
   call-built constant, callee included). As for calls, a function's directly
   returned functions are not its own code: calling a factory does not run
   them, so only a value the factory builds reaches what they reference. This covers a function passed as
   a value (`JSON.parse(text, reviver)`, `setTimeout(tick)`; a synchronous
   array callback such as `keys.sort(compare)` is a call edge above, so
   it is no closure edge), a call-built
   constant passed or referenced as a value (`parse(input, Grammar)`), the
   callbacks of such a constant (`const Rule = match(re, (s) => upper(s))`)
   and the combinator that built it (`match`). An unshadowed reference to a
   private module value, computed constants such as `const y = d * 365`
   included (#11137), is
   eligible for the same indirect reach (#18675; see the read-only rule
   above for its limits). A name the referencing code
   binds anywhere (parameter, local, inner function, nested callback
   parameter, catch binding), a name the module ever assigns or updates, and
   a reference in a type position add no edge. An owner reached from an
   export only along paths that take at least one closure edge gets a
   closure entry: at most 3 bare-call edges before the first closure edge
   and at most 8 edges in total (`MODULE_CLOSURE_MAX_HOPS`), and only when
   no bare-call path within its own bound reaches the owner from that export.
   A call-built constant owner (`ModuleFunction`) that is a graph node (a
   factory product, not a B2 value such as `Symbol(...)`, a literal or
   `new X()`) reads every entry as a closure entry, a bare call of it
   (`Rule(s)`) included, because what runs is the callback it was built from.
   A B2 value keeps its reader entries as B2 reads them. A test that names
   the constant itself keeps the `module_value_use` relation (#8568) and its
   closure entries are not consulted, so a direct value use never reads worse
   than it did before #13592's closure continuation. An
   owner with more than 32 closure entries
   (`MAX_CLOSURE_ENTRIES_PER_OWNER`) keeps none of them and reads as it did
   before closure reach (possibly `no_static_path`); the cap is not yet
   disclosed. A reassignment is a bare identifier target (`x = ...`, `x++`,
   `[x] = ...`, `({ x } = ...)`); a member write (`obj.x = ...`) rebinds
   nothing. A factory the module reassigns lends its product no returned
   references, and a named function expression's own name
   (`const label = function helper() { ... }`) binds inside its body, so it is
   never an edge to a top-level `helper`. A module value (B2) continues across
   importers only on its closure entries and on the importers that read it
   (next paragraph). A reference that
   invokes nothing (`typeof helper === "function"`, an identity comparison)
   still adds an edge; that can only turn a `no_static_path` into
   `static_unknown`, never credit a test. When some related tests reach the
   owner through plain same-module calls and others through closure entries,
   the same-module rule decides the class and the text says "same-module or
   callback callers".
   **Imported value readers (#12950).** A module that imports a module value
   by name (ES import, directly or through re-exports) and references it in a
   function or a method of an exported class, without bare-calling it, reaches
   it as a closure entry of every export that runs that code. A test that calls such an export relates to
   a change of the value, which reads `static_unknown`, never `no_static_path`
   and never `exposed` or `weakly_exposed`. A name the function binds, a type
   position, a test that replaces either module, and a reader no tested export
   reaches add no entry. A namespace member (`config.LIMIT`), a CommonJS
   `require` in the reader's exports, a default import of a value and another
   module value's initializer are not followed.
   Closure entries continue across importers like call entries, within the
   closure bound, and a call chain is preferred over a closure chain for the
   same importer export. Reach whose every entry is cross-module or closure
   reads `static_unknown` whatever the oracle, is never `exposed` or
   `weakly_exposed`, and starts no repair; the missing-evidence line says
   "only through callback or value-passing callers". When or whether the
   value runs is not modeled: a callback stored and never invoked, or run
   only at import, still counts as reach. On the eight-package unjs Stryker
   corpus (`benchmarks/mutation_spot_check/corpus-typescript.json`), this
   moves 296 caught mutants and 49 missed ones from `no_static_path` to
   `static_unknown` against main with #13719, and changes no other verdict.
   File-fact schema 13 carries the `closure` flag.

   For `export const pattern = factory(callback)` with a same-module factory
   and callback, a test can pass the imported product by reference (#18334).
   A synchronous factory with one parameter and a single return can return
   the callback itself, or a pattern object whose code calls the parameter.
   Either product can occupy the first pattern of
   `match(input).with(pattern, handler)` on an unshadowed workspace import
   of `match`, including its explicit type arguments. Only the returned
   callback can occupy the first argument of a supported synchronous array
   callback method. These relations keep the `static_unknown` ceiling. Named imports, aliases and resolved namespace
   members retain their import identity. Rebinding, a mocked module or a
   replaced participant withholds the path. Comparing the predicate's
   identity, using it as an array search value, or supplying a method's
   `thisArg` supplies no callback edge. One enclosing same-module function can decorate the product
   with `return Object.assign(input, { method: () => ...input... })`. Its
   sole return preserves the input (the callback or matcher object) as its
   target. Only plain named arrows capturing the input are supported. A
   changed target, computed added key, spread, rebinding, or replacement
   of a participant withholds this relation. A matcher object's sole
   property must survive: its static name must differ from the added keys,
   or its computed name must resolve to an unmocked workspace export built
   by the intrinsic `Symbol.for`. An unresolved or overwritten key supplies
   no path.

   **Exported object properties (#18333).** A function value stored as a
   property of an exported `const` object literal (`export const util = {
   dbl: (n) => twice(n), inc(n) { return bump(n) } }`, arrow, function
   expression or method shorthand, `as const` and `satisfies` unwrapped) is a
   same-module entry of what it bare-calls, within `MODULE_ENTRY_MAX_HOPS`,
   and the entry records the property name. A test reaches it only by calling
   `local.property(...)` on the single named import of that object from the
   owner's module, where the test file uses the local only for static member
   calls and reads (the #18443 stability rule), no test-body or enclosing
   binding shadows it, the module is not mocked, and the module is not
   bound a second time. The object records no property entries when it is
   `let`/`var`, has a spread, computed, numeric or `__proto__` key, a getter,
   a setter, a repeated key, or mentions `this`, or when its module writes,
   `Object.assign`s, deletes, aliases, re-exports by specifier or passes the
   object along. A destructured property, bracket or optional call,
   `.call`/`.apply`, `Reflect.set`, `delete`, a spy, a namespace or default
   import, a local shadow, and a call of another property all withhold the
   relation. Object property entries do not continue across importers. Reach
   reads as a same-module entry (`weakly_exposed` or `static_unknown`, never
   `exposed`). Limits: a write to the object from another production module
   or from a test setup file is not seen, and a call-built object
   (`Object.assign(f, {...})`, a chainable factory product) is not followed.
   File-fact schema 25 carries `object_property`.
3. **Heuristic relations** when tiers 1 and 2 are empty, package-filtered,
   for function, arrow and component owners, when the test body
   references the owner name and does not import that name from an
   unrelated source. The label is `SameFileProximity` (equal normalized
   file stems), then `DescribeName`, then `TestName`; with no label there
   is no relation.
   For a module function owner, a test that only uses the changed value
   outside `expect(...)` relates through the weak, oracle-free
   `ModuleValueUse` (`module_value_use`) when the import resolves to the
   owner module, with no shadow (including an enclosing describe-level or
   test-callback binding), mock or comment/string-only mention; it reads at
   most `weakly_exposed`.

   A named exported class can also be the terminal importer (#18519). Calling
   its public static method reaches a named value import that the implementation
   calls directly. The class, method and helper must retain their identities
   through imports, aliases and barrels. A replaced member, escaped class,
   computed member, type-only import or call inside a deferred function adds no
   edge. This indirect helper reach carries `static_unknown` and supplies no
   repair packet.

Relation rank, `uses_oracle` and reason:

| Relation | Rank | Oracle | `relation_reason` |
| --- | --- | --- | --- |
| `DirectOwnerCall`, `ImportAliasOwnerCall` | 5 | yes | `direct_owner_call` / high |
| `ModuleValueReference`, `ReceiverOwnerCall`, `ClassMethodCall` | 4 | yes | `direct_owner_call` / high |
| `ImportedOwnerCall` | 4 | yes | `import_path_affinity` / medium |
| `ReExportChainFollowed` | 4 | yes | `re_export_chain_followed` / medium |
| `ModuleEntryCall` | 3 | yes | `helper_owner_call` / medium |
| `SameFileProximity` | 3 | no | none |
| `ModuleValueUse` | 2 | no | none |
| `DescribeName` | 2 | no | none |
| `TestName` | 1 | no | none |

Specifier resolution: a relative specifier joins lexically, with the
directory `main`, `index` and `outDir` rules of RIPR-SPEC-0099. A
non-relative specifier resolves only through tsconfig `paths` (unless
`[typescript] resolve_tsconfig_paths = false`) or through a workspace
package name, which is always on. Anything else is unresolved, and an
owner import through an unresolved alias reports
`typescript_path_alias_unresolved`. An uncredited import through a workspace
package name that does resolve reports it too, and its text names the
resolved module and the missing call instead of the manifest (#20900). When
the test does call the import, the text says that ripr cannot tell whether that
call reaches the owner, and gives no advice to call it.

When the workspace root is known, a direct relative import must also
identify the edited file (#11034). An explicit sibling such as `x.js`
beside `x.ts` names its own file. A missing JavaScript spelling can name
one compatible TypeScript source under the extension rewrites in
RIPR-SPEC-0099. An extensionless import with competing source files,
a join above the workspace, or an uncertain file probe cannot establish
the binding. These probes use the same committed or working files as the
analysis. A possibly matching second binding still withholds credit when
another member could replace the observed one under rule 5.

Mocks and spies: `vi.` or `jest.` with `mock`, `doMock`,
`unstable_mockModule` or `setMock`, and `mock.module` from `bun:test` or
`node:test`, are mocks at any depth. A non-string specifier counts as an
owner-module mock (fail closed). `spyOn(x, "owner")` with
`.mockReturnValue`, `.mockImplementation`, `.mockResolvedValue` or
`.mockRejectedValue`, their `*Once` forms, `.mockReturnThis` or a Jasmine
`.and.` strategy (`returnValue`, `returnValues`, `callFake`, `throwError`,
`resolveTo`, `rejectWith`) removes the trusted relation and adds
`typescript_spy_fabricated_observer`; a bare `spyOn` still relates.

For a fabricated `spyOn(receiver, "default")`, an isolated relative ES import can
identify a different workspace module (#7814). A namespace receiver must
point to that module's own default function. A default-import receiver must
point to a fresh object with a callable `default` property. The test keeps
the changed owner's assertion when source resolution establishes this
separation. The proof requires a literal replacement result, a readable test
registration, an unconfigured runner and two direct project imports: the
changed owner and the unrelated receiver. Each module has an inert body
and exactly one imported binding. The guard-entry reader can then disregard this isolated spy
when checking whether the asserted input entered the changed branch. A mock, shadow, escaped receiver, forwarded
value, hidden module remapping, path outside the workspace or bare package
spelling keeps the fabrication guard.

Setup-file mocks (#15949): a mock registered by a runner setup file counts
for every test file under the config's directory, exactly like a mock
written in the test file. Configs read: `vitest.config.*`, `vite.config.*`,
`vitest.workspace.*`, `jest.config.*`, and, in every directory from a test
file up to the root, `jest.config.json` and the `jest` key of `package.json`.
Keys read, at any depth: `setupFiles`,
`setupFilesAfterEnv` and the legacy `setupTestFrameworkScriptFile`
(`globalSetup` runs in another process and registers no mock for a test).
Every string literal inside the value is an entry, read against the config's
directory and a literal `rootDir` or `root` beside it; `<rootDir>` is
stripped. An absolute path inside the analysis root is read as that file, and
one outside it names nothing. A relative mock specifier resolves from the file that holds the
mock call, not from the test. Files a setup file loads through relative
static imports, value re-exports and bare `require('./x')` statements are
read too, 2 hops and 32 files per config at most; `import type` and
`export type` load nothing. An entry
that names no workspace file (a package, a variable), a setup file that does
not parse, `automock` and automatic `__mocks__` are not modelled. A nearer
config of another project is not told apart from the one that governs:
applying both can only withhold a relation.

Runner alias stubs (#20821): a runner config that sends an imported
specifier to another workspace file replaces the module for every test file
under the config's directory, exactly like a setup-file mock of that
specifier. Read, at any depth of the same configs: `alias` as an object or as
`{ find, replacement }` entries, and `moduleNameMapper`. The first entry that
matches the specifier decides. A key is literal text, or a regular expression
of literal text around at most one `(.*)` or `(.+)` group; a target is a
literal path, `resolve(__dirname, ...)`, `new URL(..., import.meta.url)` or a
`${__dirname}/...` template. The relation is withheld only when the target
names an existing workspace file that is not the module the specifier
resolves to, does not load that module through a relative import, and lies
outside the package the specifier names. An alias onto the package's own
source keeps its credit, and an unreadable key or target proves nothing. Only
specifiers the test file itself imports are read.

Replaced methods (#15950, #6980): an instance method (not a getter, which
has the wider #13726 rule, and not a constructor) or a static method has no
tier-1 relation when the test file may replace the member. That is: the
member's name is among the file-wide replacement names (an argument token of
a `spyOn`, `stub`, `replace`, `mock`, `doMock`, `stubGlobal`,
`mockImplementation` or `mockReturnValue` call, or a `.name =` target,
hooks included); or the test body assigns the member (`c.apply =`, `c['apply'] =`), names it in a
`defineProperty` or a prototype `delete`, or calls `spyOn`, `stub`,
`replace`, `replaceGetter`, `replaceSetter`, `method` or `replaceProperty`
with the literal name as second argument. A spy that leaves the method running
does not withhold it (#22372). That needs every spy on the name in the file to
be one of these:

- `vi.spyOn(target, "name")`, `jest.spyOn(..)` or a two-argument `mock.method(..)`
  that is a statement of its own, or is bound to a name the file reads only for
  its record (`expect(spy)`, `spy.mock.calls`) or to clear or restore it;
- a spy on another object: a global such as `console`, a Node module, or a
  `const` the file binds once to an object literal.

The file must also read the member only to call it, to check it with `expect` or
to read a member of it, since `vi.mocked(cart.apply)` may give the spy a value,
and must not read the spied object by a key that is not written out
(`cart[name]`) or give any member read that way a value
(`proto[name].mockReturnValue(..)`). A spy whose member is not a plain
string (`vi.spyOn(cart, name)`) may be on any name, so it withholds unless it
calls through or is on another object. So do, wherever they stand:

- a call of `stub`, `spyOn`, `replaceProperty`, `replaceGetter`,
  `replaceSetter`, `defineProperty` or `defineProperties` on whatever object, of
  `replace` or `set` with three arguments or more, of `method` with two or more
  on anything but a `mock`, or of `Reflect.get` with two,
  when it names this member or does not write its member out, unless its first
  argument is a string;
- a write by key (`cart[name] = fake`), unless the object is such another
  object or a name the file declares with an object or array literal, `new Array`
  or a typed array and never assigns;
- a mock value given to a name that is bound to `cart[name]` or by a function's
  parameters;
- `spyOn` read as a value;
- a spy that calls through on this class in a file that calls `resetAllMocks()`,
  after which it returns nothing in Jest and in Vitest before version 3. The same option in a configuration file is not read.

Not seen: a method that is read by key, or by `Reflect.get` with a receiver, and
passed on in another way before it is faked (`const { [name]: one } = cart`,
`for (const one of [proto[name]])`).

A value given to the method of another class does not withhold it either
(#22377): `jest.spyOn(repo, "save").mockResolvedValue(..)`, `repo.save = jest.fn()`
or `vi.mocked(repo.save)` replaces the `save` of `repo`, not that of the service
under test. The object is of another class when it is `Repo.prototype`, or a
variable whose every binding of that name in the file is one of:

- given `new Repo(..)`, `createMock<Repo>()`, a TypeORM or Mongoose repository
  (`getRepositoryToken(..)`, `getRepository(..)`) or an object literal;
- given `module.get(Repo)` (also `resolve`, `inject` and `createInstance`) when
  the file shows the provider of `Repo`, as `providers: [Repo]` or
  `{ provide: Repo, .. }`. What it gives for `Repo` (`useClass`, `useExisting`,
  `useValue`, also after `overrideProvider(Repo)`) counts too, and `useFactory`
  places nothing. A provider in another
  file may give the object under test, so it places nothing either;
- given another variable that is placed;
- declared as a class which the file also uses as a value (`Repo`,
  `jest.Mocked<Repo>`, `Repo | undefined`; not `Store<Repo>`). An interface
  places nothing, since the changed class may implement it. The type of one
  declaration says nothing about another declaration of the same name that has
  no type.

Every binding of a named class in the file is an import or a class declaration: a
parameter or a destructured `C` in `C.prototype` or `new C()` may be any class.
None of the named classes may be the changed one, another import from its module,
a subclass the test builds or a `const` alias. A member of the object under test
(`users["repo"]`) is taken to be another object. A parameter, a destructured name, a
loop variable, a `Proxy` and a member of anything else are not placed, and the test stays withheld.

Not seen: the changed class when another module exports it again as its default
and the test imports it from there under another name, and a variable declared as
one class that is given an instance of another through an untyped value.

The file's any-name marker alone does not withhold an ordinary method
(a `.mock.calls` read or an index assignment sets it); the body is read
directly because that marker hides the file's names, so a hook-level
replacement in such a file is not seen. A receiver the body declares with
`new Class(...)` and assigns again (`c = new Other()`, `c ??= x`) is not a
receiver; a block-scoped redeclaration of the name is a shadow and leaves the
first binding a receiver.
An `Object.assign` onto an object the file already holds (#19707) is a
replacement too: for each `Object.assign(target, ...)`, `_.assign` or bare
`assign` call whose first argument is not an object or array literal, every
identifier of a later object-literal argument joins the file-wide
replacement names, and a later argument that is not an object literal (a
variable, a spread, a call), a literal holding a spread or a computed key,
a call whose text holds a comment marker, or `Object.assign` read without a
call may
replace any method, so no instance or static method of the file keeps its
tier-1 relation. `Object.assign({}, ...)` builds a fresh object and replaces
nothing, and so does a target that is an arrow function, `vi.fn()`,
`jest.fn()` or `new X()` of a built-in class (`Error`, `Map`, `EventEmitter`
of `node:events`, ...) whose name the file does not declare, import or assign
itself (#23421).

Replaced object-literal method (#17990): an owner whose initializer is an
object literal (`export const api = { rate(region) { ... } }`) is related on
the owner name, so the member is read from the changed line: the key of the
top-level member (a method, or a property holding a function or arrow) whose
body holds the line. A test whose body replaces that key on a local bound to
the owner (a named or default import, or `ns.api` under a namespace import)
is not related to that line: `spyOn(api, "rate")` with a fabricated value
(chained, or through the variable the spy is bound to), `stub(api, "rate")`,
or an assignment `api.rate = ...`. The finding carries
`typescript_spy_fabricated_observer`. A call-through `spyOn(api, "rate")`, a
replacement of another member, a replacement on another object and a changed
line outside a function-valued member still relate. The replacement has to
stand before the first `api.rate(...)` call in the body, and the test stays
related when the body could still reach the real member: it names a restore
or reset (`mockRestore`, `mockReset`, `restoreAllMocks`, `resetAllMocks`,
`.restore(`), a call-through (`callThrough`, `wrappedMethod`), reads
`api.rate` other than as a call, an assignment target or the argument of
`expect(...)`, destructures or redeclares `api`, or uses a `*Once` value with
more than one `api.rate(...)` call. Not read: a replacement
made in a hook or at file level, `mock.method`, `Object.assign`, a getter,
setter, computed or quoted key, and an object literal behind a type
annotation that holds braces.

Order of related tests around an inner function (#21405): when the changed
line sits in a named function inside the owner (a method, or a function stored
under a key or variable, such as `setOptions` in the object `persistImpl`
builds), the tests that call that name come before tests with the same
relation and the same strongest assertion that do not. The innermost named
function that some related test calls decides. A mention in a comment or a
string is not a call. The order chooses which test is shown first and named as
the fix site; it adds, drops and credits no test. A stronger assertion still
ranks first, whether or not its test calls the inner function.

Replaced owner function (#15939): a function owner is not related through a
test file that replaces it on its module object, wherever in the file the
replacement sits (the test body, a hook, the top level, a sibling test). The
replacements read are `stub(x, "owner")`, a three-argument
`replace(x, "owner", fake)`, `replaceProperty` and `defineProperty` naming the
owner, `mock.method(x, "owner", fake)` (or with two arguments when the file
mentions `mockImplementation`), a `spyOn(x, "owner")` fabricated anywhere in
the file, directly or through the variable it is bound to (with or without a
type annotation), and a member assignment `x.owner = ...`. The target `x`
counts when it is rooted at a local the file imports (a plain identifier, a
dotted path, a cast), at a local the test body binds with
`const x = await import(...)`, or is not rooted at an identifier at all (a call result such as `require("./m")`); a
global or a body-local object (`console`, `Date`, a fixture) is not the
owner's module. A target written as an array, object, string or number literal
(`_.replace(['a'], null, fn)`) records nothing unless a helper may reach a
module through it: a string that can be a specifier (`stub("./m", fakes)`), or
a literal that holds a name or such a string (`stub({ mod: m, owner: fake })`)
(#20913). A whole-object stub `stub(x)` or a member name that is not a
plain string literal replaces every member of `x`. A default-exported owner
is also named by `"default"`. The finding carries
`typescript_spy_fabricated_observer`. That note leaves out a
`"default"` target that is a namespace import (`import * as ns`) of another
module which writes its own default function or class (#21730): inline, or as
a name bound once to one. It stays when the test file imports the owner or a
caller of it, since credit through that file is still withheld and the note
says why. It also stays for a barrel, a namespace passed on as a value, a
member of `ns`, a second binding of the name, a test file that loads or mocks
modules any other way, and a project whose configuration can remap imports.
The note also withholds a repair packet, so a finding that loses it can
become ready for one. `spy(x, "owner")`, a two-argument
`mock.method` with no `mockImplementation` in the file, a `mock.method` whose
third argument is an options object literal (`{ times: 1 }`), a
`defineProperty` whose descriptor literal supplies no `value`, `get` or `set`,
a two-argument `replace` (`String.prototype.replace`), a replacement naming
another member and a replacement on a line that is a comment still relate.
`Object.assign(x, { owner: fake })` is read as the same member writes
(#17990): each key of an object-literal source is written on `x`, and a
source that is not an object literal, or that holds a spread or a computed
key, may write every member of `x`. The target must be rooted at an
identifier, so `Object.assign({}, defaults, options)` records nothing. A
write to the loader (`Module.prototype.require = ...`) anywhere in the file
can hand a later `require` a substitute module, so it replaces every member
of every object. So does a write to `Module._load` or
`Module._resolveFilename`, or a stub that names one of them (#22594). Two
writes replace nothing: the saved loader put back, and a function that answers
only requests equal to bare package names (`request === 'vscode'`) and returns
the saved loader's call for all others. A write to the CommonJS module table
(`require.cache[key] = ...`) does so for an owner whose module `key` may name
(#21706). The table is keyed by absolute resolved file names, so a key is
ruled out only when it is read as a relative or bare string whose last
segment, without its script extension and ignoring case, differs from the
owner's file stem (and from the directory name for an `index` module). The
string is read from a plain literal, or from a `const` whose name the file
binds exactly once, initialised with a literal or a template without
substitutions. Every other key may name the owner's module: `require.resolve`,
`__dirname`, `path.join`, an interpolated template, any other expression or
name, or an absolute or backslashed path (it could name a module that
re-exports the owner). No key is read in a file that mentions, in code, a
string or a comment, `_resolveFilename`, `_findPath`, `_load`, `_extensions`,
`_pathCache`, `registerHooks`, `require.extensions` or `Module.extensions`,
or `register` together with `node:module` or `'module'`. Nor is a key read
when the file reaches the table other than by a subscript write or a `delete`
of a whole entry: any other use of `require.cache` or `._cache` (a property
write on an entry, a read, an alias, `Object.assign`, a reassignment, even one
that only saves and restores it), or `require` held as a value (`const r =
require`, `require['cache']`). No key is read either in a file that mentions
`createRequire` in code, because the `require` it builds may be held under any
name (`rq.cache[key]`). Each `Module._cache[key]` write is judged by its key
like a `require.cache[key]` write. These conditions apply
only to a file that writes `require.cache[key]`; a file with no such write
records no module-table write. The limitation then says that the file writes
the module cache, not that it replaces the owner. `delete
require.cache[key]` only forces a fresh load and still relates. An index
write on a local (`x["owner"] = ...`, `x[key] = ...`), a destructuring target
(`({ f: x.owner } = fakes)`) and `Object.assign(require("./m"), { owner: fake
})` are read from the syntax tree as well (#21857), so text in a template
literal or a comment is not a write. A write on another name for the module
counts for the import it came from: `const o = x`, a later `o = x`, a parameter
default, or a parameter `o` of a function, arrow or method of the file that is
called with the plain name `x` in that position. Each name is followed by its
scope: `o` in one function is not `o` in another. `x.store[key] = 1` and
`put(x.store)` write a value the module holds, not the module. An unread member
name written in one of these ways counts only when `x` is a namespace, default
or `require` binding of a module that is, or re-exports from, the owner's file.
`Object.defineProperty({}, key, d)` on a literal, and a local bound to one,
replaces nothing. When the member name or the target is not readable, the
finding says that ripr cannot rule out a replacement; only a write that names
the owner on an imported local, or on the owner's module loaded in place, is
reported as one. Fixtures: `javascript_indexed_write_replaces_owner` and
`javascript_fresh_object_write_control`. Not read: a module read back out of
another object or an array (`const o = { x }; o.x.owner = fake`), `Reflect.set`,
`Object.defineProperties`, a local helper run through `.call`, a
replacement made by a helper in another file, a class constructor called with
the module, a function called where it is written, `for (const o of [x])` and
`[x].forEach(..)`, `(0, x)`, a module loaded by a computed path
(`require(path.join(..))`), and a restore before a sibling test's call (that
sibling loses its relation). An index write on the module loaded in place
(`require("./m")[key] = fake`) is read like one on its name, and a call
`replace("./m", { owner: fake })` like `Object.assign(require("./m"), { owner:
fake })`, whoever wrote `replace` (#22786). `text.replace("./m", to)` is a
text's own method unless `to` is an object literal. A helper of another name is
not read this way. The fact is text-level and can only withhold.

**Rule 4a. A new throw is not the error that names another message
(#22811).** When the change only adds a throw, its text is known (a built-in
error or a thrown literal with a plain message) and the payload needs another
message, the payload reads `broad_error` / weak. The check passes with the new
line, so its error came from another site: `rejects(build(1).close(), { message:
'closed' })` says nothing about a new `throw new RangeError('negative')` in
`build`. The message is compared as the matcher compares it: whole for
`node:assert` and AVA objects and for an anchored regex, as a part for a string
or an unanchored regex of Jest, Vitest and chai. An owner that holds `catch` or
`finally` keeps the earlier reading, because it can give the error another
message. A catch in a caller of the owner is not looked for, which only removes
credit.

**Rule 5. A default import anchors only a default-exported owner.** A bare
call `local(` through `import local from "<owner module>"` has a declaration
anchor only when the owner is that module's default export. Otherwise the
default binding is an unrelated import that shadows the owner name, for the
direct-call arm and for the shadowing check alike. A namespace binding is
never an anchor for a bare call.

A call to a static method uses the class's export binding (#18991).
For `export default class Cart`, both `import Cart` and `import Basket`
from that module can reach the method through their respective local
names. An import of `{ Cart }` reaches that class only if the module also
exports the same declaration by name (`export { Cart }`). An alias of the
declaration (`export { Cart as Trolley }`) reaches it under the alias, direct
or through a barrel; `export { Other as Cart }` does not. A shadowed local, a
replaced method or a property such as `other.Basket` does not establish the
imported receiver. A spread operand (`...Basket.items()`) is a use of
`Basket`, so a declaration in the test body shadows it as in any other call. An
object or array pattern in the test body that binds the local shadows it too.
A pattern that only mentions the name, as a property key (`{ Basket: copy }`)
or a default value (`{ other = Basket }`), does not.

The same pattern rule covers every way a test names the class or its instance
(#20127): `new Basket()`, `new shop.Basket()`, a getter read, a subclass that
inherits the method, a constructor call, and a factory function whose result
holds the instance. A pattern whose whole initializer loads the owner's module
again (`const { Cart } = await import("../src/cart")`, `require(...)`, an awaited
`vi.importActual(...)` or `jest.requireActual(...)`) binds the class itself and
shadows nothing; a load of any other module does. Type arguments, comments,
parentheses, an `as` cast and a type on the pattern do not change what is
loaded. A module held in a local first, or loaded through a helper, is not
followed and withholds credit. A
constructor call on a class name the test never imports is credited by name
alone, so there a module load keeps that credit whichever module it names.

Amended 2026-11-11 (#14241): a class declared first and exported as the default
by a later statement (`class Cart {}` then `export default Cart;` or
`export { Cart as default };`) is the module's default class like
`export default class Cart {}`, so a default import under any local name
constructs it and its methods and constructor relate through the receiver. The
class is read as the default only when the name provably still holds it: one
file-level declaration of the name, no write to it anywhere in the file (a
class binding is assignable and `export { Cart as default }` is live), and no
named export of the same class. A class with a named export as well keeps its
named-import reading; its default import is not credited. A type-only
`export type { Cart as default }` exports no value and marks nothing, for a
class and for a function owner alike.

For a top-level named `export const options = { onFocus: subscribe }`, a
Jest-style test can call `options.onFocus` after a named import or assign
`require('pkg').options.onFocus` to a local and call it. When the export
resolves to the changed module, this is a possible test path for `subscribe`
(#17493). In the absence of a stronger relation the finding reads
`static_unknown` and points to the registration. A literal test title can
supply a related row with an unknown oracle. An unindexed template title
supplies the file and line of its source. The check establishes neither
runtime registration nor whether a callback assertion observes the edit.

Amended 2026-12-30 (#22827): a direct call `api.run(..)` through a named import
of such an object relates to `run` like a call through the default object
(decision 15 below), under the same conditions on the module's functions, the
siblings and the test file. The object is one literal in a `const` that the
module exports under one name (`export const api = { run }`, or
`export { api as tools }`) and uses nowhere else. Beside its functions it may
hold plain constants, and functions written in the object: those count as
siblings that could replace a member. A namespace import, a `require()` or a
dynamic load of the module in the same test file withholds the relation, since
each reaches the object under another name. An object that comes through a
re-export, one that is the default export too, one wrapped in a call such as
`Object.freeze(..)`, and a key that differs from the function's name
(`{ go: run }`) keep the reading above.
A file that the test file loads, directly or through others, may replace the
member (rule 29). For a named object and for a default object the relation is
withheld when such a file writes, deletes or spies on the member, or uses the
imported object for anything but `api.member`.

Amended 2026-10-19 (decision 15): a default import is also the receiver of
`local.name(...)` when the owner module's one `export default { ... }`
object holds the top-level function (or `const` arrow function; a `let` or
`var` arrow can be rebound in a nested scope and stays unreached) `name` under
its own name (`{ name }` or `{ name: name }`) or a distinct, static key
(`{ publicKey: name }`, #17493). Only the exported key names a member call
on the default import. The object may also be a file-local `const` used
by `export default`, or the single object literal passed to
`Object.assign` on a local function. The assign target may be declared as
`export function` (#17493): that export exposes the function itself, and
every other use of its name in the module still counts against the
exclusive references; a specifier or variable export of the target name
withholds the relation, as the sindresorhus/is shape
(`const is = Object.assign(detect, { ... }); export default is`, with the
target an exported function declaration) otherwise reads no path. The resulting callable and target may be called directly. An ambiguous
target, rebound or escaped object, shadowed `Object`, or special function
property withholds the relation. A spread, computed key, method, getter,
explicit `__proto__` initializer or duplicate key leaves every owner unmarked, as does a
top-level name declared more than once. If a test calls a renamed key bound
to the changed owner but also uses the object elsewhere, the call supplies a
possible import path only. Its assertions cannot establish exposure. Erased
type references have no effect on runtime member stability. For a compound
returned comparison, a strict assertion on the whole renamed call witnesses
a one-line replacement when its literal inputs produce different old and new
results and its expected value equals exactly one of them (#17493).
A sibling member called as `local.other()` could replace the owner before
the asserted call (#13694 review), so each owner records the siblings whose
declaration is unsafe: it contains `this`, `import(...)`, `import.meta`, a
reference to `require`, `module`, `exports`, `globalThis`, `global`,
`window`, `self`, `eval`, `Function`, `arguments`, `define`, `process`,
`__filename` or `__dirname`, a reference
to any imported binding (relative or package), or a reference to another
unsafe top-level name (fixpoint; references match by name, so shadowing only
over-approximates). A member that is not a top-level declaration of the
module (an import, whose body is not scanned) and a name assigned anywhere in
the module are unsafe as well. A module with an `import x = require(...)`, a
namespace, or another top-level statement that escapes or hoists a `var`
marks no owner; bodiless overload signatures are not second declarations.
A test file that calls any unsafe sibling of the owner
through `local` gets no rule-5 relation for that owner; a test that never
calls one keeps it. When the owner has any unsafe sibling, a second binding of
the owner's module in the test file (another default local, a named or
namespace import, `import { default as u2 }`, a `require()`, or a dynamic `import()`/`require()`/`requireActual()`/`importActual()` of the owner's module string anywhere in the test file, hooks and top level included; a load whose whole argument is not one plain string literal, such as `require(path)`, a `${}` template or a concatenation, counts as a load of the owner's module) also withholds
the relation, since it could reach the sibling outside `local.member(` calls
(`u2.extend()`, `ns.default.extend()`, `extend()`); this is a blanket
fail-closed rule, not a check of which names the second binding uses (#13750).
A discarded method call such as `logger.require(message);` is not by
itself evidence of a dynamic module load (#18679). This exception requires
an ambient receiver and one identifier argument, with no other mention of
the receiver or `require` in the file. A bare `require(message)`,
a module receiver, signs of a loader alias, a literal specifier or a call
whose result is used keeps the previous load check.
A second binding that names a barrel counts too (#14083 A4): a named import
whose name the barrel's re-exports resolve to the owner's module
(`import { extend } from '../src/index'` where the index has
`export * from './utils'`, an `export { extend } from`, or an import-then-export
of it), and a namespace import, `require()` binding or dynamic load of a barrel
whose re-export graph reaches the owner's module by any edge. A named import
the barrel resolves to another module is not a binding of the owner's module;
one whose chain is ambiguous, cyclic or over-deep counts as reaching every
module the graph does, and mocks are ignored, so the barrel reading can only
over-withhold.
A second binding whose source the import resolver cannot place may also be
the owner's module, so it withholds too (#13750) when the specifier is
path-shaped (relative, absolute, or an alias prefix such as `@/`, `~` or `#`
that no tsconfig `paths` entry resolved), when its last segment names the
owner's module file (`@app/utils` for `src/utils.ts`, `@app/lib` for
`src/lib/index.ts`), or when it imports one of the owner's unsafe siblings by
name. An unresolved package binding that matches none of these (`vitest`,
`import lodash from 'lodash'`) is read as another module.
An inline `createRequire(import.meta.url)('../src/utils')` also counts when
the factory is a named value import from `node:module` or `module`, including
an imported alias. The literal resolves from the test file. A different
factory, an alternate base, or a dynamically computed path establishes no
second module identity through this rule.
Known limits: an unresolved package-shaped default or namespace binding of
the owner's module whose last segment is not the module's name, and an inline
loader whose path is not one plain literal (unlike a non-literal `require(path)`,
it does not withhold), are not covered. The test file must use `local` for nothing but direct
calls `local.member(` (any number of distinct members, each credited only to
the owner it names; amended #6653), anywhere in the file (setup hooks and
file-level code included), so an alias (`const m = local.name`), a reassignment, `Object.assign`
or a body-local rebinding of `local` all refuse the relation. The relation is
`imported_owner_call` and the observation guard reads `local.name(...)` as a
call of the owner, as it does for a namespace import.

JSX render reach (#15295): in a `.tsx` or `.jsx` test, a JSX element
`<Local .../>` or `<Local>` whose tag is a capitalized bare import local
counts as a call of that import for `ImportedOwnerCall`, through the same
import-source, shadow and mock guards as `Local(`. Intrinsic tags (`<div>`),
member tags (`<Ns.Item>`), type arguments (`Array<Local>`, `useState<Local>`),
type parameter lists (`<Local extends X>`, `<Local = X>`), comments and
same-line strings do not count. A render proves reach only; oracle strength
still comes from the test's assertions, and a render beside an unrelated
assertion is not `exposed`. Known limits, all fail-closed: same-file
components, re-export chains, member tags, explicit type arguments on the tag
(`<Local<T> />`) and a tag directly after JSX text (`Count<Local />`) are not
credited. A component owner with only heuristic links is advised to render
`<Local .../>`, not to add a direct owner call.
Amended 2026-12-09 (#18082): a re-export chain is no longer a known limit.
A render of an import local that reaches the owner through a bounded barrel
(`export * from`, `export { Local } from`, a directory `index`) counts as a
call of that local for `ReExportChainFollowed`, under the same chain, mock and
shadow guards as `local(`. A barrel that exports the component only under
another name, or exports its own same-named component, relates nothing.

**Rule 26. A class method that a later same-key member overwrites relates
to no test (#16261).** A class body defines its members in order, so a later
method, getter or setter with the same property key (`total`, `'total'`,
`"total"` and `['total']` are one key; `#total` is a distinct private key) and
the same `static` placement replaces an earlier one: in `class Cart { total() {...} total()
{...} }` only the second `total` runs. The earlier body stays an owner (a
changed line in it is still reported) but relates to no test, by any relation
tier, so it reads `no_static_path`, and its guidance names the later
definition instead of suggesting a direct call (which would run the later
body); the later body keeps its relations. Owners are chosen per changed line,
so when both definitions share one line the line reads as the earlier,
overwritten owner: an edit there is not credited, the fail-closed side. This
holds for every class owner shape (declared, ES default, CommonJS whole
export, inline `module.exports = class`). Not an overwrite: a getter and a
setter of one key (one accessor property), a static and an instance member of
one name (different objects), body-less TypeScript overload signatures, and a
computed key other than a string literal (`[name]()`), which is never
compared.

**Rule 27. A class expression assigned to a CommonJS named export is a class
named by the export property (#16275).** `exports.Cart = class { ... }` and
`module.exports.Cart = class ... { ... }` are the inline twins of
`class Cart {}` followed by `exports.Cart = Cart;`: their methods are owners
whose class name is the property `Cart`, whatever the expression's own id
says, since that id binds only inside the class body. A named `require` of
`Cart` relates a changed method as it does for the declared class; a test that
destructures the inner id or another export stays unrelated. The members of
one class share the one export slot `Cart`: a later top-level assignment to the
same slot (another class, a class with no method, or any other value) leaves the
earlier class dead, so it yields no owner, the fail-closed rule of a reassigned
function export (#4638), which now also counts a non-function value assigned to
the slot after the definition. An earlier one, such as the hoisted
`exports.Cart = void 0;` of compiled TypeScript and Babel output, is overwritten
by the definition and does not drop it. A whole-module
`module.exports = function NAME` has its own slot, apart from every property:
a property write on it (`module.exports.NAME = ...`, a function or a class)
leaves both live. Instance fields and the repeated-class-name guard read such a
class under the property name, not its inner id, and its `#private` methods
(like those of `module.exports = class`) are owners whose changed lines reach
owner lookup, as for a declared class.

Amended 2026-12-11 (#18258): a named export slot can bind a declared class
other than the one of the same name (`class Cart {} class Other {}` followed by
`exports.Cart = Other;` or `module.exports = { Cart: Other };`). A test that
imports `Cart` then constructs `Other`, so its calls relate to `Other`'s
methods, not to those of the class declared as `Cart`. The redirect holds only
for a closed module body (inert class and function declarations, then one plain
export write) and when `Other` has no constructor or one that only stores its
parameters or literals on `this` under keys no method shares; a constructor
that could return another object or rewrite the prototype gets no redirect. A
mocked or replaced import, or a module whose exports are ambiguous, gets none
either.

**Rule 28. A class method that a field of the same key shadows relates to no
test (#16306).** A class field is defined on each instance when it is
constructed (a static field on the constructor when the class is evaluated),
after the prototype (or the constructor) already holds the methods, so in
`class Cart { total = (n) => n; total(n) {...} }` a call `new Cart().total()`
runs the field's value, whatever the source order. A method, getter or setter
whose key and `static` placement match a field, keyed as in rule 26 (a bare
`total;` field counts), stays an owner (a changed line is still reported) but
relates to no test, so it reads `no_static_path`, and its guidance names the
field instead of suggesting a direct call. Not a shadow: a `declare` or
`abstract` field (no runtime definition), a field of the other placement, a
`#private` field beside a public method, a computed key other than a string
literal, and a field initialized from the method itself (`total = this.total;`
or `total = this.total.bind(this);`, `this` being the class for a static
field), which reads the method before the field is installed, so calling the
field runs the method body. Any other initializer still shadows. Because the
method has its own no-reach cause, a test importing a same-named package symbol
does not replace this guidance with an unresolved-alias disclosure; the same
holds for an overwritten method (rule 26). Sibling reach already treated such a
field as shadowing.

**Rule 29. A class method that an assignment replaces relates to no test
(#16314).** An unconditional `this.NAME = ...` statement at the top level of a
class's constructor, before any statement that can `return` from it, defines
`NAME` on each instance; an unconditional top-level `Class.prototype.NAME =
...` statement of the same file overwrites the method on the prototype; and a
top-level `Class.NAME = ...` replaces a static method. In each case
`new Class().NAME()` (or `Class.NAME()`) runs the assigned value. The receiver
is read through parentheses and TypeScript casts (`(Cart.prototype as
any).total = ...`, `(this as any).total = ...`), and a top-level assignment
counts only for a class a top-level declaration binds in module scope (the
class name of an inline `exports.Cart = class {}` is an export property, not a
binding), and only for a method of that declaration itself, not of an
inline `exports.Cart = class {}` sharing its name, even on the same line. Such an ordinary method (not a getter, setter or constructor) stays
an owner (a changed line is still reported) but relates to no test, so it
reads `no_static_path`, and its guidance names the assignment it found. Not a
replacement: any read of the same member in the same scope (the constructor
body and its parameter initializers, or the file's top level) outside the assignment's own target, dotted or
bracketed with a string key (`this.total = this.total.bind(this)`,
`this['total'].bind(this)`, `Class.prototype.total =
wrap(Class.prototype.total)`, `const original = Class.prototype.total;`),
since the replacement may still call the method; an assignment nested in a
condition, loop or callback, or after a possible `return`; an assignment of
the other placement (`Class.total = ...` beside an instance method,
`Class.prototype.total = ...` beside a static method); and an assignment to
an accessor, which calls its setter. As for rules 26 and 28, a same-named
package import in a test does not replace this guidance with an
unresolved-alias disclosure.

A CommonJS prototype method (`Ctor.prototype.m = function () {...}`,
#17565) is owned only when its source file reaches prototypes as
`Name.prototype.KEY` (#18227). The file's methods stay unowned, with the
`member-assigned function` disclosure, when it uses a computed key on any
prototype (`module.exports.prototype[k] = ...`), takes a prototype from the
export object, `this`, a call result or an index
(`exports.Ctor.prototype`, `require('./ctor').prototype`), reads any
`.constructor` (`Ctor.prototype.constructor.prototype = {...}`), calls
`getPrototypeOf`, deletes a prototype member, or names `prototype` outside a
member position (`var { prototype } = Ctor`): each can replace the method
without a second `Ctor.prototype.m =` write. A plain prototype read of
another object (`Array.prototype.slice`, `EE.EventEmitter.prototype.on`, a
second constructor's `Other.prototype.go = ...`) keeps the methods owned.

Rule 29 also covers a prototype write of the class's own source file that is
no top-level `Class.prototype.NAME = ...` statement (#19460): a call whose
first argument is a prototype and which takes a second argument
(`Object.assign(Class.prototype, {...})`, `Object.defineProperty(..)`), an
index assignment on a prototype (`Class.prototype[k] = ...`,
`Object.getPrototypeOf(x)[k] = ...`), a member written through a local alias
of a prototype (`const p = Class.prototype; p.total = ...`) and a destructured
`prototype`. A write whose key is a string literal or an alias member names
the one method it withholds; any other form withholds every instance method,
getter and setter of every class in the file, because the scan (the file's
text outside comments) does not tell which class a prototype belongs to. The
method reads `no_static_path` and its guidance says the file writes to a
prototype in a form ripr does not follow to one member. Not counted, because
they replace no method: a bare `setPrototypeOf(..)` call
(`Object.setPrototypeOf(this, new.target.prototype)` in an `Error` subclass),
a `__proto__` assignment, an assignment to a class's `prototype` property
itself (not writable), and the read-only calls listed below. Known limit: a
source file that re-parents an instance onto another class
(`Object.setPrototypeOf(this, Other.prototype)`) keeps its relation.

Amended 2026-12-13 (#19486), same scan and same reading. A member written on
any prototype-shaped base names the method it withholds, in any scope:
`C.prototype.NAME = ...` on a parameter or inside a function body,
`x.__proto__.NAME = ...`, `x.constructor.prototype.NAME = ...`,
`Object.getPrototypeOf(x).NAME = ...`. A bare name assigned a prototype
after its declaration (`var p; p = Class.prototype;`) is an alias like a
declared one. A prototype handed to code the scan does not follow withholds
every instance method: a call argument other than a first argument that a
second one follows (`patch(Class.prototype)`, `patch('m', Class.prototype)`)
and an array-literal element (`[Class.prototype].forEach(...)`). Exempt
calls, by their intrinsic receiver: the read-only calls listed below,
`Object.keys`, `Object.values`, `Object.entries`,
`Object.getOwnPropertySymbols`, `Object.getPrototypeOf`,
`Reflect.getPrototypeOf`, `Reflect.ownKeys`, `Object.isFrozen`,
`Object.isSealed`, `Object.isExtensible`, `Object.freeze`, `Object.seal`,
`Object.preventExtensions`, `setPrototypeOf` and a later argument of
`Object.assign`; a parenthesis after `if`, `typeof`, `return` and the other
statement keywords is not a call, and a `typeof` operand is not handed over.
A member write on the prototype of a name the file declares as a class or a
function, or imports (`Class.prototype.NAME = ...`), stays with the statement
rule above, which keeps a wrap of the original
(`Cart.prototype.total = wrap(Cart.prototype.total)`); a variable that may
alias the class (`var C = Class; C.prototype.NAME = ...`) is not exempt.
Known limits: a
prototype that leaves through a `return`, an object-literal value, a default
parameter or a member (`this.p = Class.prototype`) is not followed; a class
handed to another module is not followed.

Rule 29 also applies to the test file (#18227): a class-method relation is
withheld (`no_static_path`) when the related test file, anywhere including
hooks and top level, names the method in a `.NAME =` write, or writes members through a prototype-shaped target without
naming one: a call whose first argument is `X.prototype`, `.__proto__`,
`Object.getPrototypeOf(..)` or a local aliasing one (`Object.defineProperty`,
`Object.assign`, `Reflect.set`, `replaceProperty`, an aliased spy or a stub
with a variable key), an index assignment on such a base (`p[key] = ...`), an
assignment to `X.prototype` or its `constructor`, any `setPrototypeOf(` call,
or a `.__proto__` assignment. The scan is raw text (comments and strings
included), so it can only withhold. A file that merely mentions `prototype`
(`Array.prototype.slice.call(..)`) next to `Object.assign({}, o)`,
`const [a, b] = x` or `arr[i] = v` keeps its relation; a file that only
reads `Array.prototype` keeps its relation.
Only a read-only intrinsic called through its own receiver keeps a
prototype first argument from counting as a write (`Object.create`,
`Object.getOwnPropertyDescriptor`, `Object.hasOwn`, or `assert.equal` and its
siblings with `assert` bound to Node's assertion module). A bare or aliased
name (`const create = Object.assign; create(X.prototype, ..)`) or a rebound
receiver (`const Object = ..`) withholds the relation (#18322).
A prototype write whose key is a string literal (`jest.spyOn(X.prototype,
'other')`, `sinon.stub(X.prototype, 'other')`, `Object.defineProperty(X.prototype,
'm', ..)`, `p['m'] = ..`) names its member, so it withholds only that method's
relation; a spy on `other` leaves `first` credited. A read-only
`Object.prototype` method borrowed through `.call` or `.apply`
(`Object.prototype.hasOwnProperty.call(X.prototype, 'm')`) reads its argument
and withholds nothing (#18840).

A prototype write in another module the test file loads withholds the
relation for that file's tests only (#18873). A module that imports a class
and writes a member on its prototype (`Cart.prototype.first = ...`, a
compound assignment, a string-literal bracket key, a literal key of
`Object.assign(Cart.prototype, { ... })` or of
`Object.defineProperty(Cart.prototype, 'first', ...)`, at any depth, on a
receiver chain that starts at a name the module imports, including a
`require` binding declared inside a function) replaces the method
for every test file that loads it. The loads followed are relative static
imports, re-exports and literal `require(...)` / `import(...)` calls at any
depth, four hops and 256 files from the test file, and only into sources
this analysis read: nothing is resolved or read from disk, so an untracked
file cannot change a committed-history result. The member name joins the
test file's replacement names, so the method-replacement guard refuses the
relation as it does for a write in the test file itself; the method keeps
its relations to tests of files that do not load the writer. A patch that
still calls the original withholds too.

A static method is replaced on the class itself, so the same forms on an
imported class (`Cart.total = ...`, `Object.assign(Cart, { ... })`) withhold
the relation to a static method (#22263). Any imported object can be written
that way (`state.total = 0`), so the write counts only when the exported name
it was made on is the owner's class and the module it was imported from leads
to the owner's file through its loads. A default import or a whole-module
`require` does not show that name; its write counts when its module leads to
the owner's file and the class is a default export or has the local name. A
module that cannot be followed (a package, an alias), or that loads one and
does not otherwise lead to the owner's file, is judged by the name alone.
`Object.defineProperties`, `Reflect.set`, `Reflect.defineProperty`, a spy or stub call that names the
member as a string, and a binding from `await import('...')` are read for
prototypes and static members alike. A prototype write is still kept by member
name alone, so it also withholds a static method of the same name. What a
module leads to is every file it loads, not the binding it exports: a class of
the same name in a module that loads the owner's file withholds too.

A runner setup file counts as loaded by every test file under its config, by
the same configs as the setup-file mocks (#22263). It is the first of the four
hops above, and only files this analysis read are followed. As for the mocks,
a path is looked up beside the config and under every root the config names,
because one config file can hold several projects.

In the test file itself, `Reflect.set(Cart, 'total', ...)` and
`Object.defineProperty(Cart, 'total', ...)` replace the static method in a
hook or at the top level as well as in the test body (#22263). The target is
read by its last name (`lib.Cart` is `Cart`) from the text of the file, so a
call in a comment or on another object of that name withholds too. A default
or whole-module import counts when it names the owner's file and the class is
that export. The same
call on a target of another name replaces nothing here.

Not read: a computed key, a spread source, a bare, aliased or computed
specifier, a local name or a parameter that aliases the class
(`const D = Cart`, `patch(Cart)`), a binding from `vi.importActual` or
`jest.requireActual`, a `require` assigned to a declared name, a default
export the test file itself takes from `await import('...')` or from a barrel
and then writes by key, a write through `vi.mocked(Cart)`, a cast or a
destructuring pattern on the written member itself, a default import of a
class its module exports by name as well, unless it has the class's name, and
a class a barrel exports under another name when the writer imports that name.

### Differential evaluation through a same-module caller (#20723)

A free function or `const` arrow that related tests reach only through callers
in its own module reads `static_unknown`: the syntax does not show that a
test's input reaches the changed line, or that the helper's value reaches the
asserted one. For a Predicate or ReturnValue finding under that one reading
(never the callback, cross-module or mixed-entry readings, and never under a
static limit) the adapter evaluates the module. It reads `exposed` only when
all of the following hold; otherwise the reading is unchanged, including when
the module evaluates and no assertion tells the versions apart.

- **Edit.** The changed line is in a run of added lines that removed nothing
  and starts a whole `if` with no `else`, or a one-line `return`, that lies
  inside that run; or one added line replaced exactly one removed line and
  starts an `if` or a one-line `return`.
- **Alterations.** The module with only that change taken back: the added
  statement replaced by `;`, or the old line restored. For a relational `if`
  condition also the module with `>`/`>=` or `<`/`<=` flipped. An `if`
  condition must be a comparison (relational, `===`, `!==`), a name, a member
  read, a call or a negated one of those; `&&`, `||` and `??` are not read.
  Each alteration needs an assertion that tells it from the written module.
  The whole base file is not the alteration: in one added run with several
  arms, a test of one arm must not credit another.
- **Old module.** The same assertion must also tell the whole old module from
  the written one: every added line of the file dropped and every removed line
  put back together. The old module must load under the same rules and give a
  value other than the expected literal. Changes that cancel each other on the
  asserted input therefore earn nothing, although each differs when taken back
  alone.
- **Assertion.** `expect(<call>).toBe|toEqual|toStrictEqual(<literal>)` or
  `assert.strictEqual|deepStrictEqual(<call>, <literal>)`, where `<call>`
  calls a named or default import, from a relative specifier naming only the
  owner's file, with literal arguments (literals, arithmetic on number
  literals and plain object literals). The written module gives exactly the
  expected literal (`Object.is`) and the altered module completes with a
  different value.
- **The assertion runs.** The test file's top level, and the body of every
  `describe` in it, hold only imports (top level), function, type and interface
  declarations, `const`/`let` declarations of literals, and `describe`, `it` or
  `test` calls with a written title, a function and at most a numeric timeout.
  Any other statement anywhere there (an `if`, loop, `switch`, `try`, block,
  `return`, `throw`, other call, `require`, `await`, class) refuses the whole
  file, because it could skip a registration or fail the load. The assertion is
  a direct statement of a parameterless `it`/`test` callback reached through
  parameterless, synchronous `describe` calls. Every earlier statement of that body is a
  literal declaration or an assertion of the form above that the written module
  satisfies. A related test under a conditional-registration marker refuses.
  The test file imports only runner and assertion modules and the owner's
  module; holds no mock, spy, hook, focus or skip name (`vi`, `jest`,
  `before*`, `only`, `skip`, `skipIf`, `runIf`, `extend` and the like),
  `process` or reflective global; writes or deletes no member of `Math` or
  `Number`; and declares none of the names the case is read through. A related
  test with a module or setup-file mock refuses. A `vitest.config`,
  `vite.config`, `vitest.workspace` or `jest.config` file, or a `package.json`
  `jest` section, in the test file's directory or above refuses when it names
  `setupFiles`, `setupFilesAfterEnv`, `setupTestFrameworkScriptFile`,
  `globalSetup`, `automock`, `exclude` or `testPathIgnorePatterns`. Other
  runner settings, command-line flags and presets are not read here.
- **The module is closed.** Its top level holds only function declarations,
  `const` declarations whose values the evaluator computes or inert literals,
  type declarations, type-only imports and export lists. No value import, `let`,
  `var`, class, enum or load-time statement; nothing reassigns a top-level
  name; `Math` and `Number` appear only as property reads. Declarations are
  taken in source order: an initializer that reads or calls a later `const`
  refuses, as Node throws while loading it.
- **Evaluation.** Number, string, boolean, `null`, `undefined` and literal
  object values; `const`/`let` declarations, blocks, `if` and `return`;
  `+ - * / %`, relational operators on numbers, `===`, `!==`, `!`, unary
  `-`/`+`, `typeof`, `&&`, `||`, `??`, conditionals, template literals,
  property reads and one `?.` on literal objects, `Math.abs`, `round`,
  `floor`, `ceil`, `trunc`, `min`, `max`, `Number.isFinite`, `isNaN`,
  `isInteger`, and calls of the module's own functions with plain parameters.
  A number is turned into text only where the JavaScript spelling is certain
  (safe integers, the non-finite values and short decimals). Anything else, a
  `throw`, or a spent budget gives no value and no credit. The budgets are
  20,000 steps and 16 calls deep per evaluation, 2,000,000 steps for all
  evaluations of one module, 2,000 bytes per string, 256 values per object
  counted as a tree, 1,000,000 bytes of values constructed or copied per
  evaluation and 256 declared names per block.

The finding names the test, its assertion, the alteration and the value the
altered module gives, spelled as JavaScript spells it on one line and cut with
`...` past 120 characters. This is a reading of the source under a stated subset,
not a test run.

### Observation guard

The guard runs at ladder step 4. Predicate, MatchArm, ErrorPath and
StaticUnknown families always pass it.

- **Value families** (ReturnValue, FieldConstruction) pass when some
  strong, family-matching assertion's `observed_expression` references
  the owner, contains a changed token, or is a bare local whose first
  `local = ...` initializer in the test body references the owner or
  contains a changed token.
- **Effect families** (SideEffect, CallDeletion) pass when a strong
  assertion's observed expression shares a changed identifier token, or
  does not contain the owner name or an admitted free-function import local
  as a substring (the side channel rule, which stays a substring test so
  that it fails closed). For a direct, named-alias or imported free-function
  relation, the same module/export/call/shadow checks used by rules 5 and 7
  and RIPR-SPEC-0251 identify both named and default locals. Mixed direct and
  aliased calls retain every such local even when another call determines
  the relation kind. A same-named free export cannot stand for a method.
  Other effect confirmations and value-family rules stay unchanged (#7514).

  **Effect target (#18059).** A strong assertion whose observed expression
  is a plain state read (a name, member path or index path, optionally ending
  in `.length`) confirms a changed side effect only when that state may be
  written by the changed statement: the statement names the asserted root
  identifier as the head of an access path (a property after a `.`, a string
  or a comment is not the root; `this.<property>` counts when the asserted
  root is the instance under test), or a call hands it the root as an
  argument or receiver, or a bare, `this.` or `super.` callee that resolves
  to exactly one declaration in the owner's file names it in its body (up to
  three levels). A method call on another receiver may run test-supplied
  code unless the receiver is sealed in the owner's file: declared once, not
  exported, bound to an object literal or to `new C(..)` of a non-exported,
  non-extending class named nowhere else, mentioned elsewhere only as a
  method-call receiver (`sink.m(..)`), and with no `this` in its body. A
  parameter, an import, a global such as `console`, `process`, `globalThis`
  or `window`, an exported binding, and a private binding the file hands out
  (an exported class, a mutator that writes `sink.m = f`, a getter that
  returns it, a method that writes through `this`) can all have their methods
  replaced by a test, a hook, a helper module or a setup file, so they keep
  the reading. On a sealed receiver (or a `this`/`super` field), a method
  declared in the owner's file (a class or object-literal member, resolved
  by name to exactly one body) is read like a callee; with no declaration
  there, only a builtin collection or string method, which writes nothing
  but its receiver, is ruled out. A `new` construction reads the file's one
  `constructor` body, and keeps the reading when there is not exactly one.
  The asserted root is resolved only when it is an unrenamed named import
  (`import { log }`; an alias, a namespace or a default import names the
  state differently and keeps the reading) or a `new X()` instance. Owner
  code reaches a test-built instance under its own name, so for one, any
  member read of the asserted first property (`store.items`, `self.items`)
  counts as naming it. A test local initialized from a literal that names nothing and
  that the test never mentions again outside the assertion cannot be written
  by anything, so it never witnesses the change. Any other local (copied
  from other state, built from another call, written or passed on after its
  declaration) may hold what the statement writes. A bare name of a test-built instance (`const r = new X()`), a callee that does not
  resolve to exactly one body (an import, a method inherited from an imported
  base class, a name declared twice, a bare `super(...)`, an unreadable
  file), a spy or mock call record (`spy.mock.calls`, a local made by
  `vi.spyOn`, `mock.method` and the like), a changed line that is only part
  of a statement (unbalanced brackets, or a line that starts or ends with a
  continuation such as a call argument followed by `,`), and any observed
  expression that is not a plain state read keep the existing side-channel
  reading. Only credit is withdrawn:
  an exact `expect(log)` cannot notice deleting `audit(..)` when `audit` never
  touches `log`, so the finding reads `weakly_exposed`.

  **Declared `size` and `length` fields (#21511).** The trailing `.size` or
  `.length` of a state read is a measure of the collection before it. Directly
  on a test-built instance (`box.size`) that would leave the bare instance,
  which any callee may change. It is read as a field named `size` or `length`
  instead when the test imports the constructed class by its own name from the
  owner's module and the owner's file declares that class once, extending
  nothing, with that name as a plain instance field. An accessor of the name, a
  decorator, a constructor with a `return`, a computed `this[..]` write, or a
  mention of `defineProperty`, `defineProperties`, `Proxy`, `setPrototypeOf`,
  `prototype` or `__proto__` anywhere in the file keeps the measure reading, as
  do an inherited, undeclared or imported-from-elsewhere member. So in a `Box`
  whose added guard calls `this.flush()` to empty `items`,
  `expect(box.size)` does not observe the call. This does not establish that
  any test enters the block: an assertion on state the callee does write
  (`box.items`) still confirms the call.

  An exact `toBe`, `toEqual` or `toStrictEqual` comparison of two fixed
  literals cannot observe a changed effect (#11244). This applies to
  scalars, to arithmetic over scalars such as `1 + 1` (#20694),
  and to the all-literal containers above (#11255), even when a key
  or string names the changed call. Either operand can read a side channel,
  so `expect(1).toBe(log.length)` keeps its existing reading. A separate
  assertion in the same test can still establish observation.

  **Spied method (#18782).** A spy made in place on one method records only
  calls of that method. The rule applies when the observed expression is a
  plain state read rooted at a test local that the test body declares once
  with `const` and initializes by `spyOn(receiver, 'method')`,
  `mock.method(receiver, 'method')`, `sinon.spy(receiver, 'method')` or
  `sinon.stub(receiver, 'method')` (a plain receiver path, a literal method
  name, exactly two arguments, the factory call first in the initializer),
  and the test body names the receiver's root identifier nowhere else. The
  rest of the test file (hooks, helpers, module statements, other tests) is
  read as an allow-list: outside comments and literal text, every mention of
  that root is the receiver of a dotted in-place spy call (`vi.spyOn(`,
  `jest.spyOn(`, `sinon.spy(`, `sinon.stub(`, `mock.method(`) with one more
  plain argument; exactly one of them is the observed local's own initializer,
  and every other one is a whole expression statement left bare, silenced
  (`.mockImplementation(() => {})`, `.mockReturnValue(undefined)`) or
  restored, cleared or reset. A sibling spy bound to a name or wrapped in
  another expression, a spy given any other implementation, an assignment to
  one of the root's methods, the root handed to other code, the root's name
  anywhere in literal text or a comment (a module specifier such as
  `node:console` reaches it under another name), a backslash escape in code,
  a word of indirect access (`eval`, `Function`, `constructor`, `prototype`,
  `__proto__`, `this`, `Reflect`, `Proxy`, `globalThis`, `window`, `global`,
  `self`, `document`, `top`, `parent`, `frames`, `require`, `module`,
  `setTimeout`, `setInterval`, `stubGlobal`, `defineProperty`,
  `getPrototypeOf` and their siblings, `importActual`, `requireActual`,
  `createRequire`, `extend`, `toSatisfy`), a dynamic `import(..)` or
  `import.meta`, a local declaration named like a spy framework (`vi`,
  `jest`, `sinon`, `mock`, `spyOn`), or non-ASCII literal text keeps the
  reading. The parsed file must also pass a name allow-list: every identifier
  it reads is bound in an enclosing scope of the file (an import that is not
  type-only, a declaration, a parameter) or is a test-runner or value global
  (`describe`, `it`, `test`, `expect`, `assert`, `vi`, `jest`, `sinon`,
  `mock`, the hook names, `console`, `undefined`, `NaN`, `Infinity`, `Math`,
  `JSON`, `Number`, `String`, `Boolean`, `Array`, `Error`); every
  module it loads is a relative path or `vitest`, `@jest/globals`, `sinon`,
  `chai`, `node:test` or an assert module; and it holds no `this`, `super`,
  `with`, ambient `declare`, overload signature, namespace, re-export,
  `import =`, computed property key, parameter default that reads a name or
  holds a function, or member access whose key is not a number literal. A name
  the file does not bind could be the global object under another name. Both
  files are read through one more check: the text mask the textual scans use
  must agree with the parser, byte for byte, about what is code (every
  comment and string body blanked, everything outside comments, strings,
  regexes and templates unchanged), so a `/` or a quote the mask misjudges
  cannot hide a statement from them. The test file also spells no `try`,
  `catch`, `finally`, `then`, `allSettled`, `rejects`, `throws` or
  `toThrow`, and `Promise` is not a known global. A
  framework object (`vi`, `jest`, `sinon`, `mock`, `chai`) appears only as
  `name.member` with a member that makes, restores or resets spies (`spyOn`,
  `fn`, `spy`, `stub`, `method`, `restore`, `restoreAll`, `reset`,
  `restoreAllMocks`, `clearAllMocks`, `resetAllMocks`) or `expect`/`assert`,
  and a package import keeps a known name: a spy registry or a fake clock
  can observe a sibling call. A value imported from a relative module is only
  called (`run(2)`, `new Cart()`), never stored, passed or turned into text,
  and no relative module is imported as a namespace. A callback handed to a
  runner function (`test`, `it`, `describe`, `suite`, a hook, or a chain from
  one such as `test.each(rows)`) takes no parameter: a runner context can
  carry the captured console output. Neither file holds a class, a named
  function expression, or a function expression or arrow anywhere but as the
  whole initializer of a variable or (test file only) written directly as an
  argument of a runner function, or as an empty parameterless argument of
  any call (a library may run a callback from deep inside its own recursion,
  as `JSON.stringify(nested, replacer)` does); no call goes through a parameter or a plain variable; and
  the functions a file names do not call one another in a cycle. The owner's
  functions call no function of the file or of a relative module at all. A
  recursion can sit one call away from a stack overflow, and the deleted call
  would be that call. Neither file holds a loop (`for`, `for..in`,
  `for..of`, `while`, `do`), and a runner function takes a string title and
  callbacks only: a loop sets how long a test runs, and a time limit
  (`test('t', fn, 400)`, `{ timeout: 400 }`) can turn the cost of the deleted
  console call into a different result. For the same reason the
  changed line is at most 240 bytes and each file at most 64 KiB. So
  does an observed local that leaves the assertions: each of its mentions in
  the file must be its one `const` declaration or a read inside an `expect`
  or `assert` call. The same holds for a test file
  that cannot be read. Files other than the owner's and the test's are not
  read; a setup file that forwards one receiver method to another is a
  declared limit. The
  call record then confirms the changed side effect only when the changed
  statement may move it. It cannot when the changed line is one whole call
  statement (`callee.path(..)` and nothing else) that does not spell the
  method name, is ASCII, holds no flow or loop word (`throw`, `await`,
  `yield`, `delete`, `break`, `continue`, `for`, `while`, `do`, `of`, `in`,
  `with`), assignment, update, template or generic, non-null or tagged call,
  keeps the callee and its `(` on one line, and is a `console.log`, `info`,
  `debug`, `warn` or `error` call while the spy is on another `console`
  method, with arguments that are only string, number, `true`, `false` or
  `null` literals and no `%` (a `%j` format can throw), in an owner file that
  uses `console` only as the receiver of direct calls. That file must also
  pass the name allow-list above, spell no word of indirect access, no
  `toString` and no stack word (`stack`, `trace`, `captureStackTrace`,
  `prepareStackTrace`: a deleted line shifts later line numbers), hold no
  backslash in code or non-ASCII literal text, and keep every code line a
  whole statement: a lone `;`, or a line that begins with a name, a quote or
  `}` and ends with `;`, `{` or `}`. A brace-less `if`, `else` or loop head
  would take the next statement once the call is deleted, and a line without
  its semicolon could join the next one, so the changed line itself ends
  with `;`. The file holds no template literal (the changed line could be
  text inside one), no `try`, `catch`, `finally`, `then`, `async`, `await`,
  `yield` or `Promise` (a handler or a rejection can absorb a stack overflow
  and so measure how deep a recursion got, which one call fewer per frame
  moves) and no class. A name declared as a function, or bound to one, is only called
  there too (`String(run)` is its source text), and every function
  expression or arrow in the owner's file is the whole initializer of a
  variable: one held by an array, an object or an argument list is readable
  through its holder, and the inner name of a function expression reads it
  as well. An argument that is a name, a member read, an operator, a
  spread or a nested call can throw on the test's input, and so can a helper
  or a global conversion (`BigInt('x')`), so each keeps the
  reading. A computed or call-result callee, a `new`, a method on any other
  receiver (including `this` and `super`), any other `console` method
  (`trace`, `assert`, `table` and the timers write through `error`, `warn` or
  `log`), any bare callee, an unreadable file,
  an assertion that combines two records, a spy declared outside the test
  body (a hook or module scope), and a spy whose target is not one literal
  method keep the reading above. A
  chain after the factory call (`.mockImplementation(..)`) does not change
  the target. The assertion reads the spy itself or its call record
  (`mock`, `calls`, `callCount`, `called`, `notCalled`, `calledOnce`,
  `calledTwice`, `calledThrice`, `args`); a test file that spells an order
  or stack member (`invocationCallOrder`, `callId`, `calledBefore`, `stack`
  and the like) keeps the reading, because a silenced sibling spy shares
  that counter. Outside the static model is a file other than the
  owner's and the test's (a
  setup file, a module either one imports) that forwards one method of the
  receiver to another. Only
  credit is withdrawn: `expect(warn.mock.calls.length)` after
  `vi.spyOn(console, 'warn')` cannot notice deleting `console.log(..)`, so
  the finding reads `weakly_exposed`.

**Rule 6. Value-family references match whole identifiers.** In the value
branch, "references the owner" and "contains a changed token" mean a whole
identifier occurrence: the characters on both sides are not `[A-Za-z0-9_$]`.
A member segment counts (`ns.price(` and `c.total(` reference `price` and
`total`). `address` does not reference `add`, and `totalAmount` does not
contain `amount`. The one-hop initializer uses the same test.

**Rule 6a. Value keywords are not changed tokens (#17137).** The guard's
identifier tokens (changed and observed, in every family) skip the value
keywords and global literals `true`, `false`, `null`, `undefined`, `this`,
`super`, `void`, `typeof`, `instanceof`, `Infinity`, `delete`, `await` and
`yield`. They name no binding, so a constructor default `this._hint = false`
does not flow into `const result = program.verbose(false)` merely because
both spell `false`. A chaining-identity assertion `assert.equal(result,
program)` on that local reads `weakly_exposed` (commander.js
`_showSuggestionAfterError`, whose mutant survives the suite). Owner
references and non-keyword changed tokens keep their credit.

**Rule 7. An alias-rename local counts as the owner.** In the value
branch, the observed expression also references the owner when it names,
as a whole identifier, the `local` of an `import { owner as local }` that
gives the same test its `ImportAliasOwnerCall` relation. The one-hop
initializer accepts the same local. This makes RIPR-SPEC-0102's stated
`exposed` class hold. RIPR-SPEC-0251 extends this to a renamed default
import of a default-exported owner, and its rule 2 drops either local
from owner credit when a body-local destructuring names it
(`const { p } = helpers`). For the alias rename this also drops the
`ImportAliasOwnerCall` relation; a default import keeps its
`ImportedOwnerCall` relation, which the import record proves.

**Rule 30. `result.current` of a rendered hook reads the hook call
(#21694).** A Testing Library hook test reads the hook's return value as
`result.current`: `renderHook(() => useThing(1))` renders a component whose
body is the callback and stores what it last returned. Before any relation or
guard reads a test, an asserted read of that value is rewritten, in the
test's analysis view, into the callback's call (`expect(result.current.label)`
reads as `expect(useThing(1).label)`), so every rule applies to it as it does
to the direct call: an exact assertion on the changed field or value is
credited, a sibling field or a truthiness check is not, and the rules that
read the call's arguments see them. The test must establish the reading:

- `renderHook` is imported under its own name from `@testing-library/react`,
  `@testing-library/react-hooks`, `@testing-library/react-native`,
  `@testing-library/preact` or `@testing-library/preact-hooks`. A project
  module that exports a `renderHook`, a renamed or namespace import, and a
  declaration in the test file or in an enclosing `describe` promise no such
  contract and keep the
  assertion's own spelling.
- The test body calls `renderHook` once, in a `const` declaration that binds
  either the `result` property (`const { result } = ...`,
  `const { result: hook } = ...`) or the whole return value
  (`const view = ...`, read as `view.result.current`).
- The first argument is a parameterless concise arrow whose whole body is one
  call, on one line, through a name or a member path (`() => useThing(1)`). A
  block body, a callback with parameters (its inputs come from
  `initialProps`), and a body that wraps, negates, indexes or combines the
  call are not read.
- Nothing can replace `renderHook`: no `jest.mock` / `vi.mock` of the test
  file (or a setup file) names that package, no namespace or default import
  binds it, no analyzed source spells `renderHook` as a quoted string (a
  `spyOn` names its member that way), no `__mocks__/@testing-library/`
  stand-in is among the analyzed sources, and none of the usual config
  files (`package.json`, `tsconfig.json`, `tsconfig.base.json`, `jsconfig.json`,
  `jest.config.*`, `vitest.config.*`, `vite.config.*`, `babel.config.*`,
  `.babelrc`) in the test's directory or above it, up to the analysis root,
  spells `testing-library` inside the value of a `moduleNameMapper`, `alias`
  or `paths` key (a whole key; a package name such as `tsconfig-paths` is
  not one). A mapping value that is not a literal object or array there is read
  in three more forms only (#23026): a number or keyword, which is no
  mapping; ts-jest's `pathsToModuleNameMapper(compilerOptions.paths, ..)`, alone or
  spread into a literal, whose entries come from the `paths` of a tsconfig
  that is read as a file of its own (the file must bind the function from the
  `ts-jest` package and declare none of that name, and bind
  `compilerOptions` once, from `./tsconfig`, `./tsconfig.json` or
  `./tsconfig.base.json`, and use it in that call alone); and a name (a shorthand property included) that the
  same file declares once as an untyped `const` with such a literal and
  uses nowhere else. Any other value (another call, a value another file
  exports, a name the file touches again), a literal with any other spread
  in it, an array with an entry that is not an object or a string (`[lib]`),
  a literal that is built on (`[].concat(more)`) and a member written or
  called through the key (`config.alias[..] = ..`, `config.alias.push(..)`)
  cannot be read and refuse; so does any mention of such a key in a config
  whose comments and strings cannot be told apart from its code. This is a text read of those names only: a pattern that matches the
  package without spelling it, or a config under another name, is not seen.
- Only assertions follow the render: the declaration binds the result alone
  (`const { result } = ..`, `const { result: hook } = ..` or `const view =
  ..`), the `renderHook` call ends its line, and every later line starts with
  `expect(` with an argument that makes no call, continues a matcher chain
  or closes one, holds one statement, and has no callback, no assignment,
  no `++`, `--`, `delete`, `await`, `new` or template literal, and after the
  `expect(..)` nothing but members and calls that close on the same line
  with no call inside their arguments (`.toBe((act(flush), 1))`,
  `.toBe(1) || act(flush)` and `.toBe(1), act(flush)` refuse, #23026; an
  asymmetric matcher such as `expect.any(Number)` is such a call too). A returned function called
  (`result.current.open()`), `act`, a rerender, a store written, a timer
  advance or a wait can change the hook's state between the render and the
  assertion, and a direct call does not model that, so such a test keeps its
  own spelling.
- Outside its declaration, every use of the bound name is an asserted pure
  read: `expect(` directly followed by `<name>.current` and then only plain
  members, non-null marks and literal number indexes up to the end of the
  argument (`expect(result.current.items[0].label)`). Any other use keeps
  the assertion's own spelling: a rebinding, a shadowing declaration (a rest
  binding included), a write through `current` in any spelling (inside an
  `expect` argument too), an alias or destructure of `current`, a result or
  `current` handed to a call, an asserted expression with a call or an
  operator in it, a `toSatisfy`, `satisfy` or `satisfies` matcher, which runs the test's own
  function on the value, and a throw or rejection matcher anywhere in the
  test (a member named `rejects` or with `throw` in its name), which calls
  the function `expect` was handed. Another object's `result` member and a member named
  `expect` are not the bound name or the assertion entry.
- The callback holds the test's only call of the hook, and every assertion
  that reads the value compares it with a literal. A second call or a
  computed expected value (`toBe(useThing(1))`, `toBe(expected)`) is read by
  rules whose facts were taken from the test as written.

Every position is read with comments and literal text blanked in place, so
a comment between `expect(` and the read, in any script, hides nothing: all
the reads the rule accepted are rewritten, or none is (#23026).

In the rewritten view the callback's own copy of the call is dropped, so the
rules that count a test's calls of the owner see the calls a direct test
would make. The rendered evidence names the hook call as the observed
expression.

The rewrite is made once per run on the extracted tests and is not stored in
the fact cache. The test keeps the body as its file spells it beside the
rewritten one, and the rules that find a test's text in its file (to read
what else the file does, or the loop a test sits in) use that spelling, so a
rewritten test changes nothing for them or for the other tests of its file.
It does not apply to a test that drives the hook before asserting, to effect
edits (#20694), to a helper that wraps `renderHook` (#18016) or to a
`renderHook` a project module re-exports.

In JSX and TSX tests, bare calls must occur in code. Text such as
`<b>price(1)</b>` and quoted attribute values do not supply that evidence
(#7365). A quote or apostrophe in JSX text can hide a real call from the
line scan. For example, `render(<b>{name}'s total {price(1)}</b>)` can
still establish the call when the test declares `render` as an unchanged
identity helper. The parser must find the call as an entire child value
under intrinsic elements or fragments in the observed expression. This
recovery excludes calls inside callbacks, attributes or calculations.
The existing import, shadow and assertion rules still apply.

**Rule 7a. A Testing Library text query pins changed rendered text (#17571).** For a return-value
change of a component owner, an assertion whose observed expression is
`screen.getByText(<literal>)`, `await screen.findByText(<literal>)` or `screen.getByRole(<role>, {
name: <literal> })` (`findBy*` only when awaited, optionally followed by one member read such as
`.textContent`, or the same query destructured from `render(...)`) reads `exact_value` / strong and
observes the changed sink when: the test renders the owner as a JSX element; `screen` or `render` is
imported from `@testing-library/*`; the literal is rendered text of the changed line (a quoted
literal that a child container can evaluate to, or a JSX text child) that one of the old and new lines
renders and the other does not; and the literal appears nowhere else in the owner source; the test
body names it on no JSX line and quotes it exactly only on `expect(` lines. The query throws unless
one element's whole text is the literal, so it fails on one side of the diff.

Because the query searches the whole document, the credit also requires that nothing else can put
the literal there or name an element with it (review of #18212, each shape confirmed by a real
vitest run that passes on the old source, the new source and a mutant of the changed line):

- both lines are readable (an escape, a template substitution or an unpaired quote such as `Don't`
  leaves a line's texts unknown, not empty), they are equal once every rendered text is blanked
  (the edit changes rendered text only, never an attribute or expression), and every spelling of
  the literal on each line is rendered text: `aria-label="Save"` names a `ByRole` element without
  rendering text;
- every `render(` or `rerender(` call in the test body renders one JSX tree of the owner element
  (props only string, number, boolean or `null` literals; a trailing comma is formatting; a quoted
  prop holding a character reference such as `n="&#49;0"` is refused, since JSX decodes it) and
  attribute-free lowercase DOM wrappers with no text or expression children. A sibling component,
  a `wrapper` option, any other render-like call (`renderWithProviders(`) and any render-like call
  outside the file's test bodies (a setup hook, a helper) withhold the credit;
- the owner source opens no JSX element of another component (`<Legend />`, `<motion.div>`): a
  child can render the literal while the test's props skip the changed arm.
- the changed line is a self-contained `return <jsx>` line and every rendered owner element's
  literal props decide each top-level `{...}` container on it: on the side that renders the
  literal its arm is selected, and on both sides each container selects a plain arm (a string
  literal or JSX with no expression or call) or nothing (review 6280290294 of #18729: an
  imported-constant arm, an `n + "+"` arm and a helper-call arm rendered the text while the props
  skipped the changed arm). A condition is decided only for comparisons (`===`, `!==`, `==`, `!=`,
  `<`, `<=`, `>`, `>=`), `!` and truthiness of literals and shorthand-destructured props the owner
  never reassigns; a missing prop, a default, `&&`/`||`/`??` inside a condition, or `0 && x`
  leaves it undecided and withholds the credit. `undefined` is an identifier a module or local
  binding can set (`const undefined = true`), so it decides no condition and is no literal prop.
  Any use of the prop outside the parameter list and the returned line (a shift assignment such as
  `n >>= 1`, a destructuring assignment `[n] = [9]`, a statement before the return) counts as a
  reassignment.
- the query's `screen` is the Testing Library import: code in the test file outside its imports,
  comments and single-line string contents that declares, destructures, takes a parameter named or
  keys a mock with `screen` (a test body, an enclosing `describe`, a `vi.mock` factory, code after
  an import on the same line), assigns a member of it (`screen.getByText = ..`), or mocks a
  `@testing-library/*` module withholds the credit (CodeRabbit on #18729). For either receiver,
  `render` is Testing Library's own: imported unaliased from `@testing-library/*` and never
  rebound in the file, with any `rerender` destructured from it. A project `render`
  (`../test-utils`) can wrap the tree in providers that render the text (Graphite on #18729).
- text is compared whitespace-collapsed, as Testing Library's default normalizer does, so an
  attribute such as `aria-label="Save  now"` still counts as a spelling of `Save now`; a literal
  inside a tag's attribute expression (`data-status={"9+"}`) is never rendered text. A character
  reference (`&#32;`, `&amp;`) on either line or in the owner withholds the credit, since JSX
  decodes it in text and attribute strings.
- no owner element joins text from several pieces: Testing Library matches an element's own text
  nodes joined, so `<span>9{"+"}</span>` renders `9+` unspelled; a text run or `{...}` container
  counts only as the sole child of its element. The changed line is the owner's only `return`, a
  statement of its own body (never of a callback or an `if`), and the owner's only edit: the old component is read through the new source, which does not show a
  dropped `n = 9;`.
- a `ByRole` name never comes from `aria-labelledby`, and the changed text is the whole name of a
  `<button>`, `<a href>` or heading of the queried role. Nothing around it can hide or rename it:
  its enclosing elements are plain containers with only `className`, `type`, `href`, `key`,
  `disabled` or `onClick`, and nothing beside it in the button holds text, and the line changes no other text. Otherwise visible
  siblings of an `aria-hidden` copy supply the name on both sides (Devin on #18729).
- nothing in the test can rewrite the rendered page before the query (comment 8008253719 of
  #18729; `document.querySelector("span")!.textContent = "9" + "+"` passes on both sides of the
  edit). The assertion is a top-level `expect(` statement of an inline test callback, and every
  statement up to it is a `render(`/`rerender(` call, a read (`expect` and its matchers, `screen`
  or destructured queries, `querySelector`, `getAttribute`, member reads, literals and locals so
  built) or a declaration of a read, a render result or an uncalled function. An assignment, an
  unknown call, a function argument or any control flow withholds. So does the file when it names
  `document` outside an `expect(` line, runs an unknown call or statement at module, `describe` or
  hook scope (`expect.extend(..)` included; hooks may only call `vi.`/`jest.`/`cleanup` or assign a mock or literal to a
  variable), or mocks `react`, `react-dom` or a subpath.

Limits: RIPR does not read the runner's setup files (`setupFiles`, `setupFilesAfterEnv`) or what an
imported module does on load (`import './h';`). One that writes the page or replaces `render` is not
seen, nor is a helper or hook the owner calls that writes the page. An owner that names `document` itself withholds.

A regex or function matcher, `{ exact: false }`, `queryBy*` (whose meaning depends on a negation the
assertion record does not carry), `getAllBy*`, and a literal another arm renders keep their reading.
A weak finding on a component's returned JSX names a rendered-text query as its next step, not an
equality on the returned element. An edit inside a tag (`href`, `disabled`) keeps the general advice,
and a text is quoted only when it is all its element holds (not `Total:` in `Total: {n}`).

### Changed-line shapes

**Rule 15. A changed line whose value reaches the owner's return reads as a
return-value change (#9435, 2026-10-22).** Five shapes carry no `return`
keyword, so the probe-shape classifier reads them as unrecognised and a
strong exact assertion on the owner stays `weakly_exposed` with
`preview_advisory_only`. Each now reads as `ReturnValue` when the structure
below holds, and keeps the old reading otherwise. A shape that does not
prove its condition costs an abstention or a gap, never a credit.

1. **Declared concise arrow.** `export const f = (n) => n * 2;`, when `f` is
   the owner itself (a local arrow nested in the owner binds another name
   and returns nothing), returns its body, including a body that passes a callback
   (`xs.reduce((a, b) => a + b, 0)`). A body with a comparison operator or
   a type argument (`<`, `>` outside the `=>` of a callback), a curried
   arrow (the body is itself an arrow head) and a block body keep the old
   reading: a comparison is a predicate boundary that an exact value does
   not witness.
2. **Compound assignment to the returned state.** `this.balance += amount;`
   or `t += i * 2;` (any of `+= -= *= /= %= **= <<= >>= >>>= &= |= ^= &&=
   ||= ??=`) where the target is a plain name or `this.name`, the old
   statement wrote the same target, and the owner body has exactly one
   `return`, at its top level and after the assignment, whose whole
   expression is the target. Every block enclosing the assignment is a
   `for`, `while` or `do` loop (a branch may skip it; a loop over an empty
   input may run zero times, the same limit every return-value credit has
   when the test's inputs never reach the changed line), the body has no
   nested function, class or method, and no other statement writes the
   target between the declaration and the return. For a `this.name` target
   no call may sit between the assignment and the return, because a method
   (`this.reset()`) can rewrite the field unseen. The changed span is the
   statement between the common prefix and suffix of the old and new line,
   widened to the nearest `;`, `{` or `}`, so one statement of a minified
   line is read alone.
3. **Edited arm of an unchanged conditional.** `return c ? a : b` where old
   and new differ in exactly one arm and `c` is one comparison of an owner
   parameter the body never writes (`===`, `!==`, `==`, `!=`, `<`, `<=`,
   `>`, `>=`, either operand order) with a number, a plain string (no quote
   or backslash inside), a boolean, `null`, `undefined` or a member path
   (`Level.High`). It is
   credited when a strong, pinned, exact-value assertion of an oracle
   relation calls the owner with a literal argument that provably selects
   the edited arm: numbers compare by value; strings, booleans and
   `null`/`undefined` by equality. A member path requires the same canonical
   runtime enum declaration and member, rather than the same local spelling.
   Named import aliases, bounded named/star re-exports (including an imported
   local subsequently exported), and `namespace.Enum.Member` retain that
   identity. The owner may import its enum from a third module. A different
   export from the owner's own module is a different binding. Missing,
   unreadable, ambiguous, cyclic, over-deep or mocked provenance credits
   nothing. Only ordinary enum declarations with statically named members
   and literal/implicit initializers supply a terminal identity; ambient or
   const enums and arbitrary member-bearing objects remain unknown.
   Owner parameter/body shadows, test callback/enclosing/file bindings,
   root reassignments, member mutation/deletion and root escapes withhold
   credit. Known mutation or escape through another imported alias of the
   same enum declaration also withholds credit; a bare call to an unrelated
   imported function is not an enum mutation. A namespace enum-object read
   (`levels.Level`) can escape, while a proven scalar member read
   (`levels.Level.High`) retains identity. Calls through a grouped enum
   member, including non-null/optional invocation and a tagged template,
   are possible receiver escapes; cast
   and generic-call tails also remain unknown. Grouping a scalar member
   read alone does not withdraw a separate canonical witness. The test check
   also rejects grouped member updates, assignments and deletion. Whitespace
   or comments after an optional-call token do not establish read-only use,
   and optional generic invocation is still invocation. Scalar unary minus,
   logical not and ordinary comparisons remain reads. Unmasked Unicode-escaped
   runtime identifiers make stability unknown; escapes confined to strings or
   comments do not. The test check
   covers the whole file, including setup hooks. Distinct source files
   collapsed by extension
   stripping (for example `constants.ts` and `constants.mts`) make that
   module's enum identity unknown, even when an import names its extension.
   A re-export statement supplies an exported binding, never a local import
   for the owner's condition; owner roots use only actual module imports or
   declarations. A same-named local object beside a canonical re-export is
   still an unknown member root.
   Supported function type annotations and import/export syntax are not
   runtime escapes. The
   assertion must observe the owner's whole result (not `price(150) > 0`),
   through the owner's name or an import alias, and an expected value that
   provably equals neither the old nor the new arm is dead and credits
   nothing. Two
   different member paths decide nothing, because enum members may share a
   value. A moved condition is a boundary change (RIPR-SPEC-0027), not this
   rule.
4. **Generator loop bound.** `for (let i = 0; i <= n; i++)` against
   `i < n` (or the descending `>=`/`>` with `i--`; the header is
   `let`/`var i = <integer literal>` stepping by one, and the bound is a
   read-only owner parameter or an integer literal), in a generator whose
   loop is a direct child of the generator body with no `return` or `throw`
   before it, and whose loop body has a plain `yield` at its own top level
   (no `if`, `?`, `&&` or `||` before it there) and no `break`,
   `continue`, `return`, `throw` or write to the counter. The extra
   iteration yields one more element when the counter reaches the bound,
   so an exact assertion on the whole drained sequence (`[...gen(3)]` or
   `Array.from(gen(3))`) from a call whose literal argument satisfies
   `init <= n` (`init >= n` descending) sees it. An assertion on a prefix
   (`gen(3).next().value`), a call whose counter cannot reach the bound,
   a conditional `yield` and a non-generator owner keep the old reading:
   an extra iteration of a search or accumulation need not change the
   result.
5. **Text only one version can return (#21009, #21141).** A strict equality
   assertion (`toBe`, `toEqual`, `toStrictEqual` or an identity assertion) on
   the owner's whole result expects a string literal, and exactly one version
   of the owner can return it for the arguments of that call. The assertion
   can fail on both when the expected text occurs in an arm that the
   tested input skips. For one replaced predicate line, the call reading
   below can rule out that credit (#22431). What a version can return
   is an over-estimate. It is any sequence of the texts that reach a `return`
   through `+`, templates, names, properties, `join`, `concat` and the
   functions of the same module, whatever the conditions and the order. A text
   that may be cut or recased on the way (`slice`, `replace`, an index)
   counts as its characters in any letter case. So do the texts of the
   arguments, property names where they are listed or serialised (the
   positions of a text or an array are such names), patterns, and the digits of
   numbers. Any member read may be a `length` or an `index`, and so gives
   digits. `undefined`, `null`, `true`, `NaN` and the `typeof` words count
   where such a value can appear: `JSON.stringify` writes `null` for `NaN`, and
   a function with a block may end without a value. Code under a literal `if (false)`
   does not run.
   The reading is refused, and nothing is credited, when a value that reaches
   the result comes from an import, a class instance, or a function, method or
   syntax form the reader does not list. It is also refused for a method
   owner, a generator, an argument that is not a literal in the assertion, an
   object or array that an imported function may change or that code outside
   the module can reach (exported, or passed on whole), a test that replaces
   anything (`mock`, `spyOn`, `stubGlobal`), and an assertion that is not a
   plain statement of a test body without branches, early exits or
   assignments. An added or deleted line of a larger edit also needs the same
   difference between its module with and without the line, and a line that
   decides something (`if`, a loop, `case`, `?:`, `&&`) keeps its own reading.

**Rule 16. Playwright Test specs of pure functions (#9434, #9651, #9652).** A spec
that imports `expect` and `test` from `@playwright/test` reads like its
plain form in seven places:

1. `expect.soft(x).toBe(y)` is an `expect(x).toBe(y)`: a soft assertion
   records its failure and fails the test when it ends.
2. An `await test.step(name, [options,] body)` (or a returned one) whose
   `test` is the named import runs `body` inside the test and rejects with
   its failure, so the assertions in `body` are the test's own. A step that
   is not awaited or returned floats, and a `test` bound elsewhere has no
   such `step`.
3. `toThrow(/^message$/)` (and `.rejects.toThrow`) with a pattern anchored
   by `^` and `$`, no top-level `|` and no flag but `u` pins the whole
   message, like rule 10's `node:assert` regex. Jest and Vitest test the
   regex against `error.message`, so `/^blank$/` matches `blank`.
   A pattern with no anchor, no flag but `u` and no sign but escaped ones
   (`/bad/`, `/v1\.2/`) searches the message for that text, so it separates
   the versions as the string payload `toThrow('bad')` does (#23515). A
   class such as `\d`, an alternative or the flag `i` stays broad.
4. A moved threshold of an unchanged returned conditional
   (`weightKg > 5 ? 900 : 400` becoming `> 25`: same parameter, same
   comparison, one number differing, arms distinct constants) is a
   return-value change. It is credited when a strong exact assertion of an
   oracle relation observes the whole owner call with a literal argument the
   old and new threshold put on opposite sides of the comparison (`20`), and
   the expected value is one of the two arms. An argument outside that
   interval, an expected value equal to neither arm, a wrapped call and
   equal arms keep the old reading. A `return` or `throw` inside a loop above
   the conditional, or between that loop and the conditional
   (`hit = true; break;` and then `if (hit) return 400;`), may end the call
   first (#21365), so neither this rule nor the changed arm above credits the
   call then, unless the expected value is a constant that exit cannot give
   (`return 400` above, `900` expected). An exit whose value the text does
   not show, a `throw` in an owner with a `catch`, and a `break` or
   `continue` to a label whose statement holds the changed line may give any
   value. The same holds for a string
   argument whose length equals the number a changed `.length` comparison
   names.
5. A message that is one template literal with interpolations (`not a
   count: ${text}` becoming `not a number: ${text}`, the same expressions
   in both) is read as fixed text around holes. An anchored `toThrow`
   pattern separates the versions when its literal text can be the whole
   message of exactly one version for some filling of the holes, and the
   same call fills both. The test's literal argument then yields the text
   the pattern pins on one version and cannot on the other. A pattern that
   fits neither or both versions, a changed or different interpolated
   expression, a second throw site, and unanchored, flagged or substring
   payloads (`toThrow("...")`) keep the old reading.
6. A changed field of a single-line returned object literal
   (`return { area: w * h, perimeter: 2 * w + h };`, one `key: value`
   differing from the removed line) is observed by an assertion on that
   field of the owner's result: `d.perimeter` for `const d = dims(3, 4)` or
   `dims(3, 4).perimeter`, including the second term of an `expect.soft`
   pair. The base must be the owner call or a local alias of it; a field
   whose value is unchanged, another object's field and another owner keep
   the old reading.
   A test can also bind a scalar field directly with `const { role } = mk("bo")`
   and assert its old or new value. A renamed binding (`{ role: tier }`) reads
   the same field. The callback must follow its plain destructure immediately
   with the exact assertion. The owner must synchronously return that literal
   object, with scalar fields or unchanged parameters as its other values.
   A sibling field, a default initializer, or an expected value shared by
   neither version supplies no such observation (#18256, item 1).
7. `test.describe(name, body)` (and `.describe.serial`, `.describe.parallel`
   and `.only` on them) is a suite spelled as a member of the `test` root
   (#10177). Its nested tests are extracted like those of a `describe`.
   `.skip` and `.fixme` stay inactive, and a `test` that is not the runner
   import is not a suite root.

**Rule 17. `t.skip()` / `t.todo()` inside a test body withdraws the test
(#9497).** A `node:test` (or AVA-style) callback whose first parameter calls
`<param>.skip(...)` or `<param>.todo(...)` anywhere in its body is reported
by the runner as skipped or todo and passes however its later assertions
would have gone. It registers no running discriminator, exactly like a
`.skip` registration: the test is not extracted and its assertions earn no
credit. The check is textual and fail-closed (a conditional `t.skip()` also
withdraws the test) but ignores comments, string literals and calls inside
a nested callback that rebinds the same name (a subtest's own context); `skip` / `todo` on any other receiver, or a callback
without a context parameter, is unaffected.

Amended 2026-12-26 (#21841): tape and tap also take `{ skip, todo }` on one
assertion, after its message (`t.equal(f(), 1, 'm', { skip: true })`). A
skipped check is not evaluated and a todo check may fail while the run passes,
so that assertion is no oracle; the rest of the test reads as before. The
options are found by the method's count of checked values: none for `pass` and
`fail`, one for `ok`, `notOk`, `true`, `false`, `truthy`, `falsy`, `assert` and
`snapshot`, two for the others. An object among the checked values
(`t.deepEqual(f(), { skip: true })`) is data. An object literal in the message
place is read as options too, as tap does (tape 5 ignores options there, so
this withholds more than tape needs); a name or call there is taken for the
message. After the message, only literals, `undefined` and an object
literal whose `skip` and `todo` are absent, `false` or `undefined` keep the
credit. A name, a call, a spread, a computed key, an accessor or `__proto__`
gives none. The same property reader decides a registration's options, which
may also be written with a cast (`{ skip: true } as any`). Fixtures
`javascript_tape_assertion_switched_off` and
`javascript_tape_assertion_left_on_control`.

Amended 2026-12-26 (#21749): the same calls count under another spelling. A
context destructured in the parameter (`({ skip }) =>`, `({ skip: bail }) =>`)
or in the body (`const { skip } = ctx`, `const bail = ctx.skip`) counts when the
name is called, and so do `t['skip']()` and `t?.skip()`. The test is no longer
withdrawn: it stays indexed for reach and its assertions give no credit, as for
a registration under a condition. ripr then sees the assertion and does not
offer it again as a repair. This covers the calls above and:

- mocha's `this.skip()` in the callback, or in an arrow function inside it, and
  Playwright's `test.skip()`, `test.skip(condition)` and `test.fixme()` in a
  running test;
- any of these calls in a `before`, `beforeAll`, `beforeEach`, `setup` or
  `suiteSetup` hook, and a context skip in `afterEach`, for every test of that
  suite and its nested suites, wherever the hook is written. The hook is a bare
  name the file does not declare or import from another module, or a member of
  `test`, `it`, `describe`, `suite` or `mocha`; its callback may be a function
  the file names. A hook of a sibling suite, `after` and `afterAll` change
  nothing;
- `.each(table)` or `.for(table)` where the table is, or names in the same
  file, an empty array or object literal that the file never fills or hands on,
  or the result of `.filter(..)`; `map`, `slice`, `sort`, `reverse`, `flat`,
  `Object.entries` and a spread are read through;
- a suite registered by `describe.each` over such a table.

A conditional skip withholds the credit too: whether it is taken is not read. A
table imported from another file, returned by a call, filled by `push`,
`unshift`, `splice` or an index, or assigned again keeps its reading. Fixtures `typescript_setup_hook_skips_suite` and
`typescript_setup_hook_runs_suite_control`.

**Rule 18. A returned expression that agrees on every asserted input is
unexercised (#9497, #12380).** For a changed complete one-line `return <expr>;`
(or the reduction of a multi-line `return` described below) in a
fixed-signature owner, when every strong assertion of every oracle-eligible
related test observes owner calls whose arguments are all literals, and the
old and new expressions evaluate to the same value on each of those
inputs, no assertion can tell the versions apart and the finding reads
`weakly_exposed` (an untouched clamp arm, the other branch of a ternary, a
bound whose changed side no input reaches). The evaluator is exact and
small: number, string and boolean literals, the owner's parameters,
`+ - * / %`, comparisons, `&&` `||` `!`, unary `-`, conditionals (only the
selected arm is evaluated), template literals with literal substitutions
`typeof` of a literal-bound value (its kind string),
`String(x)` and `JSON.stringify(x)` of a literal-bound integer, boolean or
string (#12296),
`toLowerCase()` / `toUpperCase()` / `trim()` / `trimStart()` / `trimEnd()` on
a literal-bound string of printable ASCII characters (#17985),
`replace(a, b)` / `replaceAll(a, b)` with two printable-ASCII string
arguments (a non-empty pattern, a replacement without `$`) and
`slice(start)` / `slice(start, end)` with integer bounds of magnitude at
most 1e9 on such a string
(#19680), `substring` / `substr` with the same bounds and `as`, `satisfies`
or `!` on a read value (#20446),
literal arrays of these values (a spread of an evaluated array included,
no holes, at most 16 elements) with `sort()` / `toSorted()`, with no
argument (by plain-ASCII string form, which needs integer numbers) or one
concise two-parameter arrow comparator that answers every pair with a
number and opposite signs for swapped pairs (#19680; arrays compare
element by element, never by `===`, and only this rule reads them) and
`Math.min` / `max` / `abs` / `floor` / `ceil` / `trunc`. Anything else
(a free identifier, another call, a non-literal argument, mixed-type
coercion, a parameter reassigned in the owner, a class pin credit, a lookup
table change) makes the answer unknown and keeps the existing verdict, so
the rule only withdraws credit and never adds any. The changed return must
be at the owner's own function level (no earlier arrow, `function` or
method head, since a nested parameter can shadow the owner's), the observed
value may call nothing but the owner directly, and `0` versus `-0` counts
as different values. An additional mixed-case probe can distinguish case conversions
when the asserted printable ASCII inputs contain no letters (#18256).

A strong equality assertion with the same literal on both sides
(`expect("0 items").toEqual("0 items")`) always passes, holds no owner result,
and is skipped by this rule, so it cannot keep the existing verdict beside
other assertions that agree on both versions (#21629). The two sides must be
spelled alike. An array or object literal counts only when the matcher name
read is `toEqual`, `toStrictEqual`, `deepEqual`, `deepStrictEqual`, `eql` or
`eqls`; chai's `to.deep.equal` is read as `equal`, so a container under it is
not skipped. It is not skipped when the test body counts its assertions
(`expect.assertions`, `expect.hasAssertions`, `plan`), holds `throw`,
`.fail(..)`, `.unreachable(..)`, `.ifError(..)` or `process.exit`, or calls
`fail(..)`, `done` with an argument or `reject(..)`, since the test may then
fail because of where the assertion sits.
Different literals (`expect(true).toBe(false)`, a failure marker) and a
literal beside a computed side (`expect("0 items").toEqual(plural(0))`) are
never skipped, and a local bound to a literal is not read as a literal. A test
holding only the discarded call and the tautology, with no other test, reads
`weakly_exposed` because no assertion observes the owner. Stated limit: only
the test body is read, so an assertion count declared in a hook or setup file
is not seen. A test that fails by another unlisted means (a `done` that is
never called, a helper that throws) is also a limit.

A one-line replacement inside an `if` arm is judged only on the calls that can
run it (#20446). A call whose literal arguments provably leave the arm untaken,
by the same reading as the unentered-guard rule (#8569), passes on both
versions, so it neither keeps nor withdraws credit; at least one other call
must agree. A condition on `const type = typeof input;` is read as
`typeof input` when the owner declares no other `type`. The owner's module must
not name the owner again, and an unreadable condition keeps the verdict.

A changed line inside a multi-line `return` (#12380) is judged on the
enclosing expression, never on the line alone: the continuation line of a
boolean `return`, the first line, or a `? ...` / `: ...` arm of a conditional
reduces to the whole `return` argument, and a property line of a returned
object literal reduces to that one property value (a computed key, method,
shorthand, spread, or a second property on the changed line is not reduced).
Both versions of the owner are parsed, the old one by replacing the changed
line with its counterpart, and a pair is used only when every byte outside
the selected expression is identical in both, so an edited key, a
neighbouring property or a guard on the `return` line is never hidden behind
the evaluated expression. A class member owner parses inside a class
wrapper; any parse failure keeps the existing verdict.

When either version contains `typeof`, the probe also tries other value
kinds (a string, `true`, `false`, `0`) for every argument, and flips boolean
arguments, because a shifted number cannot separate a kind test.

For a weak assertion on `return Math.floor(amount * 0.9);`, a change to
the multiplier's spelling alone reads `infection_unknown` (#11034).
The adapter makes no assumption about the binding of `Math`. Rounding can
leave a tested result unchanged. For example, multiplying 2 by either
0.9 or 0.8 and rounding down gives 1. This rule requires the same bare
identifier and one unsigned decimal multiplier. A proven unentered branch
still takes precedence. Arithmetic outside the call, such as `amount - 10`,
keeps its existing reading.

An exact assertion can also miss the edit. At 2 the usual nearby inputs
all yield the same rounded result in both versions. For this one change,
try the ceiling of the reciprocal of the absolute
difference between the factors, capped at `Number.MAX_SAFE_INTEGER`.
For example, multiplying 2 by either 0.9 or 0.9000000000000001 and
rounding down gives 1. At the cap, the two rounded results differ by 1.
If the estimate exceeds the cap and the results still agree there, try
`2^52`, the largest safe power of two. For 0.3 and 0.30000000000000004,
the products round down alike at the cap but differ at `2^52`.
Use a probe only if the evaluator confirms different results. A probe
establishes that some input separates the versions. Only the actual
asserted inputs determine whether the tests do. When all such results
agree, the finding reads `infection_unknown` without an assertion repair.
An exact check at 20 still distinguishes 18 from 16.

This check requires a single-line replacement in a module containing
only one exported function, its one parameter and the returned expression.
It requires a direct owner call and declines a shadowed `Math`, parameter
writes and references in the oracle files that could replace the global.
It does not inspect external runtime setup. The existing literal grid
remains available outside this case.

A guard inside an arrow method of a returned object reads the arrow's own
arguments (#21649). The owner body is a single `return` of an object literal
without `this`, `import` or `require`, the changed line is inside the first
statement of one of its arrow properties, an `if` whose condition calls and writes nothing, the arrow's
parameters are plain names with no defaults, and the owner's module names the
owner once. Every test file that names the owner imports only the owner (by
name, or as the default import of a default-exported owner) and the test
runner, exports nothing, uses the owner and each `const` built from it only to call the
literal's own function properties, and makes no member call on what such a
call returned. No other scanned workspace module names the owner, writes a
specifier of the owner's module (a test helper, a barrel, any importer; a
specifier whose last segment is the module's file name counts), lists a
directory and loads by a computed path, or, for a default-exported owner, takes
a default (a default or namespace import, a `default` re-export, `require` or
`import()`) from a non-relative specifier other than `node:`, which a package
name, `#imports` or a bundler alias could point at the owner. No scanned module
writes `import.meta.glob` or `require.context`, and the workspace holds no
`.vue`, `.svelte` or `.astro` file. The scan includes the declared
`handwritten_files`, reads the analyzed snapshot, and refuses when a file or
the workspace is over the read limits. The owner's module does not load itself.
Neither it nor a test file that names the owner binds `Set`, `Array`,
`undefined`, `NaN` or `Infinity`, or uses `Set` or `Array` other than in a
type, `new Set(..)`, `x instanceof Set` or a static call such as
`Array.isArray(..)`, so `Set.prototype.add = ..` refuses. When every such call of the guarded
method provably leaves the condition false (or true, for an `else` arm), an
`exposed` or `weakly_exposed` reading is withdrawn. A `new Set` of primitive
literals, with or without plain type arguments, reads its `.size`; no other
rule reads it. Anything else keeps the verdict: a call that enters the guard, a
computed argument, the object or the method passed on, an inherited member such
as `valueOf`, `setOf.call(..)`, a condition over a closure variable, a mock or
a helper import. The remaining limits keep the withdrawal where a caller may
exist: the scan does not follow a computed specifier that no directory listing
accompanies; it does not read generated files, pruned directories such as
`node_modules` or `dist` (declared `handwritten_files` excepted), or script in
non-TS/JS files such as HTML or MDX; and a named-export owner reached only
through a bare specifier that never spells its name (a namespace import of its
package read reflectively) is not seen.
The fixture is
`typescript_returned_arrow_guard_unentered`, and
`tests/returned_method_guard_tests.rs` pins the controls.

The `String` / `JSON.stringify` fold holds only for the built-in globals. It
is refused, and the existing verdict kept, when an owner parameter is named
`String` or `JSON`, or when the owner's file mentions either name in any
form other than a plain `String(...)` or `JSON.stringify(...)` call: a
module-scope `const` / `let` / `var`, function, class, import, export,
assignment or member write, and any reference to `globalThis`, `global`,
`window`, `self`, `eval`, `with` or `Function` (which can rebind a global).
The check is an allowlist over the comment- and string-masked source, and an
unreadable file refuses.

The two versions must also differ on some probe input, so an equivalent
rewrite is never reported as unexercised. Each numeric argument is probed at
its asserted value, its neighbours, `0`, `1` and `-1`; when that does not
separate them, the probe also tries each number literal the edit added or
removed (at most three per side) and its neighbours, so a bound edited far from the
asserted input (`Math.min(100, ...)` to `Math.min(200, ...)`, asserted at 40)
still reads unexercised (#9436). An operator edit changes no number, so it
keeps the boundary-witness reading. A boolean argument is also probed at its
negation, and a printable-ASCII string argument in upper case, in lower case,
padded with a space on each side, empty (#17985), doubled, and repeated past
64 characters (#19680) and past each whole number up to 10,000 that the edit
adds or removes (#20446, an added `.slice(0, 100)`); an array argument is probed reversed and with an
element below every other appended (#19680), so `a && b` changed to
`a || b` with only the `(true, true)` and `(false, false)` rows, and
`s.toLowerCase()` changed to `s` with only a lower-case input,
`replaceAll` changed to `replace` with only a one-match input, and a `slice`
bound changed with only an input shorter than both bounds, and a dropped
`sort` with only an already sorted input, read
unexercised, while a row or input on which the versions differ keeps the
verdict. `crates/ripr/tests/typescript_literal_inputs_agree.rs` holds the
production-path positives and negatives; the honesty-corpus fixtures
`typescript_and_to_or_agreeing_rows` and
`typescript_case_call_dropped_fixed_point` must not promote, and
`typescript_and_to_or_split_row` and `typescript_case_call_dropped_changed_input`
must stay `exposed`.

A numeric identity operand is a separate case (#11034). When the only edit
to a first-statement return adds or removes a trailing `+ 0`, `- 0`, `* 1`
or `/ 1`, the adapter compares the two finite numeric results on each
strongly asserted call. Each assertion must read a complete call with
numeric literal arguments. The return expression must have no calls or
grouping. Equal results across these calls leave infection
unknown, even if the probe grid never finds a difference. A call returning
`-0` before the edit and `0` afterwards still separates the versions.
A string, BigInt, unsupported input or parameter default supplies no such
numeric evidence. This rule makes no claim of equivalence on other inputs.
Dropping a literal `+ 0` or `- 0` term stays outside this comparison:
RIPR-SPEC-0248 excludes literal terms, and their credit stands.

Rule 18 also reads a changed compound assignment to state the owner returns
(rule 15's `this.total += amount` then `return this.total`; #10850). When the
old and new statement write the same target with the same operator, the new
state is a function of the prior state and the operand alone, so the operands
(`amount` and `amount * 2`) are compared exactly as the return expressions
above, at the literal arguments of each observed call, with the same probe-grid
separation requirement. The call is read through any plain receiver
(`cart.add(0)`, a test-local `new Cart()`, a file-level instance or a fixture
receiver). Because the state accumulates across calls, every owner call that can move it
must be one of the evaluated strong assertions' calls: the test body holds no
other mention of the owner (a weak assertion's call, a bound, extracted or
optional call all count), the test file names
the owner nowhere outside its test bodies (no hook, describe-level binding or
helper), and every sibling test of the file that names the owner is itself a
related candidate. State seeded in another module stays unseen; a parameter
reassigned in the owner, an operand the evaluator cannot read (a loop variable,
a field, another call) or a different operator keeps the existing verdict. The
rule only withdraws credit: a separating input such as `add(5)` pinned to `10`
stays `exposed`.

A strict numeric expectation can also fail on **both** versions (#6594).
For `return amount - 10` changed to `return amount - 20`, a call
`price(150)` returns 140 before and 130 after. A test expecting 131
fails twice. The finding reads `weakly_exposed` if every strong assertion
on an oracle-eligible test is a direct `toBe`, `toEqual` or `toStrictEqual`
check of this kind. A pin of either 140 or 130 keeps its credit.

This check requires one changed line, a module containing only the exported
synchronous function, and one ordinary parameter. Each return adds or
subtracts a constant from that parameter. The input, constant and expected
value must each be an unsigned decimal integer within the 32-bit range.
A named import must identify the owner file unambiguously. A wrapped
result, an unknown value, an ambiguous import or another strong observation
outside this shape keeps the previous verdict.

The converse grants credit in one narrow case (#16325). A changed
conditional that gains a comparison clause (`years >= 5 ? 20 : 0` to
`years > 5 ? 20 : years === 5 ? 15 : 0`) names no single boundary, so the
RIPR-SPEC-0027 witness cannot read it (#11442). For such a predicate the
finding is witnessed when a strict exact assertion of an oracle-eligible
related test reads the whole result of one owner call whose arguments are
all scalar literals, the old and new `return` expressions evaluate to
different values on those arguments, and the expected scalar literal equals
exactly one of the two. A strict matcher (`toBe`, `toEqual`,
`toStrictEqual`, or one that compares by identity such as `strictEqual`)
then passes on one version and fails on the other. When several tests are
related, this assertion identifies its own test for the exposed finding’s
headline (#17225). RIPR-SPEC-0224 requires a unique file and start line.
An expected value that matches neither fails on both versions and grants
nothing. Two zeros of opposite sign also grant nothing because a `===`
comparison accepts them alike. One
argument must also be exactly a literal compared with its parameter in the
code of the old or new line, outside comments and strings (`5` against
`years >= 5`): an input off every compared
literal (`price(150)` for `amount >= 100 ? 120 : amount` to
`amount > 100 ? 130 : amount`) separates the versions only through a changed
arm value and says nothing about the predicate. A comparison with a computed
or parenthesised side has no such literal (#21469). There the arguments must
instead put it on its boundary: both of its sides, evaluated on the literal
arguments, are the same number (`x + 1 >= 100` at `99`, `Math.floor(x / 2) >
100` at `201`). A minus sign before a number is part of the literal. This
way in, and the literal one where the condition already names a boundary
(`x >= 100 && x <= 500`), are open only when the test body has no statement
that can leave or skip a part of it (`if`, a loop, `switch`, `try`, `return`,
`throw`), so the assertion runs. The changed line must be a
one-for-one replacement of the owner's complete one-line `return`, the owner
a synchronous, non-generator function whose changed `return` is its first
statement (nothing after the opening brace, on the declaration line or
between it and the return) and which never reassigns a parameter.
The declaration, the return and the closing brace may share the changed line
(`function ok(a, b) { return a + 1 <= b; }`) when the return is the whole body
and only its expression changed. Such a line keeps the comparison the parse
found, so an input off the boundary earns nothing (#22299).
For a one-line edit of a comparison, an argument may tell the versions apart
without spelling the boundary (`n * 2 > 50` called with 25, `n > 50` to `n > 40`
called with 45), and the comparison may have no boundary the reader can name.
When both versions of the function can be run on the arguments of an exact
assertion (RIPR-SPEC-0027, #22276), and the changed one alone returns the expected
value, that call is a boundary witness (#22299). It is none when a branch, loop or
early exit in the test may skip the assertion, when the expected value is an array
or object, or when the edit also changes the signature, an arm of a conditional
or a second statement of the line, which the test could see instead (a changed
text counts, also one of the same length). At most 200 different calls of a finding
are run. The same runs can withdraw credit on a single replaced predicate
line, including a change to a constant or to both a comparison and its
returned text (#22431). An exact primitive check cannot witness it when
neither version returns the expected primitive. A derived input for a
changed constant must also distinguish the returns. A rewrite that merely
reverses the operands and operator can keep a passing boundary test.
A promise check on a plain return fails on both versions. A surrounding
`Promise.resolve` can wrap that return for `.resolves`. An outer `await`
unwraps it again. A built-in `Promise.reject` cannot supply a fulfilled value.
An exact primitive comparison with the wrapped promise itself fails on
both versions. A test can bind `Promise` or replace the wrapper method.
In either case the reader cannot infer a promise from the wrapper name.
A direct check can distinguish an object with a callable `then` from a
primitive, even when awaiting the object gives that same primitive.
The reader cannot use the raw comparison to prove what `await` observes.
For `then: done => done('text')`, the single parameter receives the
fulfillment function and the only expression calls it with a string
literal. The reader can compare that string. A block, an additional
parameter or a computed argument leaves the settled value unknown.
When a plain value replaces such an object, `await` can still give the
same string while `.resolves` fails on the plain value.
After an inner `await` consumes a thenable, a second promise check fails
unless the test wraps the value again.
A one-line function that cannot be run (an `async` or generator function,
destructured parameters, a library call) reads `weakly_exposed`, as the same
function over several lines does.
A negated, loose (`equal`), relational, partial or asymmetric matcher, a
non-literal expected value or argument, a wrapped or partial read of the
result, a promise modifier anywhere in the test (whitespace after the dot
included), a shadowed owner name, a lookup-table change, a `return` that
mentions `String` or `JSON` (a module binding can rebind the global the
evaluator folds), one that mentions `Math` when the owner's or the test's file
does more with `Math` than call its functions and read its constants, names
the global object or `stubGlobal`, or loads a module only for its side effects,
one that mentions `Math` when any other file ripr read, without tests of its
own, may replace a member of it (an assignment, also through a cast or an
alias, `Object.assign(Math, ..)`, `spyOn(Math, ..)`, `stubGlobal('Math', ..)`;
a replacement inside an installed package is not seen), or an expression the
evaluator cannot read on the asserted input grants nothing. `discount(6)` and `discount(4)`, which give the same value on both
versions, stay `weakly_exposed`.

**An exact assertion credits a guard the change adds when nothing else can
give the asserted value (#12459).** `if (input.startsWith("data:")) { return
input; }` compares nothing at a boundary, so the RIPR-SPEC-0027 witness cannot
read it, and the finding stayed weak after a correct test was added. The
finding is witnessed when, for one strict exact assertion (`toBe`, `toEqual`
or `toStrictEqual`, not negated) on the whole result of an owner call:

- the added `if` has no `else` and is a statement of the owner's body, the call
  can reach no written `return` or `throw` before it, and its condition holds
  for the arguments, which are literals or the test's own literal constants;
- its block returns exactly the asserted literal;
- no exit of the function before the change can give that literal;
- no other exit of the changed function can give it either, so the assertion
  would not hold with the guard deleted;
- the assertion runs whenever its test runs: not under a condition, after a
  possible early return, in a test whose code names `skip`, or inside a `try`,
  and a `test.each` table read from a variable must be one whose rows ripr
  reads.

An error thrown by a function the owner calls is not read. A test that meets one
fails on the changed code, so it does not hide a gap.

An exit is ruled out by its exact value, by a literal beginning or end that the
asserted string does not have, or by its type. For `return protocol + input`
called with `("data:x", "https://")`, every result begins with `https://`, so
`"data:x"` cannot come from it. With an empty protocol it can, and the finding
stays `weakly_exposed`. The end of a body that can be reached gives
`undefined`. One exit that cannot be ruled out grants nothing. The owner must be
a synchronous, non-generator function or arrow function, declared once and
not exported under another's name or reassigned. A parameter that is written or shadowed where an
exit reads it is unknown, and a module that names `String.prototype` is not
read. A guard with a parsed comparison (`length > 5`) keeps the boundary rules.

**Rule 19. A same-file assertion helper called with literals is its asserts
(2026-10-22, #9636).** Extends decision 19(b) for literal-argument call-site
rewrites of helpers that decision 19's pass leaves untouched (multi-statement
bodies, string, boolean, `null` and negative-number arguments); decision 19's
own pass runs first and a call it rewrites is never rewritten again. `function checkPass(score, want) { assert.equal(passes(score), want); }`
called as `checkPass(50, true);` from a test reads as the helper's assertion
statements with each parameter replaced by its literal argument, as if written
out at that point (the rewrite keeps every line number). It is credit or
unknown only: the rewritten assertions pass through the ordinary oracle
admission, so a weak or unrecognised assertion is no stronger than when
written inline; no new finding kind or repair rule is added and the ordinary
classifier applies. It applies only when all
of these hold, and otherwise the call reads as before:

- the helper is a top-level, non-exported, non-async, non-generator function
  declaration, declared once, whose parameters are plain identifiers (no
  default, rest or destructuring, none named `assert` or `expect`) and whose
  body is only call statements rooted at `assert` or `expect`, one per line,
  with no `this` or `arguments`;
- the file mentions the helper only at its declaration and at direct calls,
  and holds no `eval`, `with` or `\u` escape;
- the call is a top-level expression statement, alone on its line, of a
  top-level `test`/`it` callback that is a synchronous function with no
  parameters and holds only expression statements, with exactly one argument
  per parameter, each a string, number, boolean or `null` literal (a negative
  number is parenthesised);
- a parameter is used in the assertions only as a plain value: not as a member
  name, assigned (including `<<=` and `>>=`) or incremented, inside a string, template or comment, or as
  the object of a member access or call when the argument is a number; the
  assertions hold no closure, template or backslash, and no `{` (every one is
  refused). A rewrite that does not parse is discarded and the original source
  is read.

A helper in another file, a call under a
condition or loop, a computed argument, or a helper with control flow stays `no_static_path` exactly as before.

**Amendment (2026-12-25, #21528, #21474).** A helper may also be a function
held in a top-level, non-exported `const`:
`const check = (n, want) => { expect(fee(n)).toBe(want); };`, the same on one
line, or a function expression. It is read under the conditions above; `let`,
an `async` function, a wrapped function and a `const` that declares several
names are not. This holds for decision 19's pass and for a value helper
(#17569) too. When every call of a helper is inlined, the reading of a change
the tested inputs cannot show also uses the inputs the calls pass:
`check(0, 0)` does not show `n * 2` changed to `n * 3`, and `check(4, 12)`
does. Where decision 19's pass reads the call, it may pass a local of the test.

The test may stand in a `describe` or `suite`, at any depth, whose callback
takes no parameters and holds only expression statements: nothing there can
bind a name the helper reads. An argument may also be a list or an object of
literals on one line (`check([0, 1], false)`), when the helper reads that
parameter once and as a whole. Written twice it would be two values.

**An exact assertion on a collapsing projection of the owner earns no exact
credit (#18185).** A value-seam `exact_value` assertion whose actual expression
names the owner only inside projections that commonly map the old and the new
result to the same answer does not confirm the changed sink and reads
`weakly_exposed`: an ordering comparison (`<`, `>`, `<=`, `>=`, `instanceof`,
`in`), `%`, boolean coercion (prefix `!`, a ternary condition, the left side of
`&&`, `Boolean(...)`), `typeof` / `void`, `Math.sign`, `isNaN` / `isFinite` and
the `Number.is*` / `Array.isArray` checks, a predicate method
(`.includes`, `.has`, `.startsWith`, `.endsWith`, `.some`, `.every`, `.test`)
on or around the owner value, the length of a stringified value
(`String(score(1)).length`), and `.length` / `.size` of
the owner value when the changed line may keep the length (it returns a string
or array literal, or pads with `padStart` / `padEnd`, and calls no
length-changing method such as `.slice(`). `assert.strictEqual(score(1) > 0, true)`
passes on `n + 1` and `n + 2`, so it reads weak.

Every other expression keeps the reading it had before this rule. A lossless
projection still discriminates: `String(score(1))`, a character of it
(`String(score(1))[0]`, `.charAt(0)`), `Number(score(1))`,
`score(1) === 3`, `score(1) * 10`, `score(1) + 0`, `.toString()`, unary minus,
member and index reads, and `??` / `||` fallbacks. A holding inequality is not
one of them: `assert.strictEqual(score(1) !== 2, true)` rules out one value and
rule 9b reads it weak (#19028), also when 2 is the old result and the test
would catch that one edit. Value-preserving wrappers
(`await`, parentheses, non-null `!`, `as T`, `satisfies T`, a receiver chain,
type arguments, one-argument `Array.from` / `JSON.stringify`) are read through
before the context is judged. When the owner appears more than once, one
value-bearing occurrence keeps the reading
(`typeof price === 'function' ? price(150) : 0` is judged by `price(150)`). A
local initialized from a collapsing projection (`const ok = score(1) > 0`) is no
owner alias for the one-hop credit, also when the initializer names a token of
the changed line (`const ok = score(total) > 0` while `total + 1` becomes
`total + 2`); the initializer is read to its statement end across lines and
brackets, and one that cannot be closed keeps the prior reading. An alias has
no changed-line context, so the two context-dependent projections keep their
prior reading there: its `.length` is judged as a length the edit moves, and a
boolean coercion (`const ok = !score(1)`) as one over a boolean value. Same-length literal swaps read through any other path are
the #17980 literal-collapse judgment.

**A dropped boolean operand needs a tested input it decides (#16969).** When the
only difference between the old and new changed line is one operand of a `&&`
or `||` chain, added or dropped (`ArrayBuffer.isView(p) && !(p instanceof
DataView)` against `ArrayBuffer.isView(p)`), an `exposed` value-seam result
(return value, field construction or predicate) reads `weakly_exposed`, and the
missing evidence names the operand, unless a related strong value assertion
(`exact_value`, whole-object equality or snapshot) of an oracle relation reads
the whole result of an owner call whose literal arguments make the old and the
new returned expression evaluate to different values (the rule 18 evaluator).
The returned expression is a one-line `return`, the multi-line `return` rule 18
reads, or the body of an expression-bodied arrow owner; it must run on every
call. Reaching the owner with a `true` and a `false` input says nothing about
the operand: only an input on which the other operands leave the result open
and the operand closes it tells the versions apart. Any call, member,
`instanceof`, non-literal argument or other expression the evaluator cannot
decide is no witness, so the rule fails closed. A literal operand (`&& true`)
is not judged, so a literal `x || d` fallback stays with the #15285 input-class
rule alone; a fallback that names something also needs this witness, because
a falsy `x` changes nothing when the fallback holds the same value.
The operand is found at any split of the longer line, so an operand sharing
text with its neighbour (`x > 0 && x < 10` against `x < 10`, `on && only`
against `only`) is read, and an optional-chaining member (`b?.c`) is one
operand. A `||` operand next to `&&` (`a || b && c` against `a && c`) is a
regrouping, not a dropped operand, and is not read. The evaluator folds only
literals, parameters, arithmetic, comparisons, conditionals, boolean
operators over boolean values, the rule 18 `Math` helpers and the `String` /
`JSON.stringify` folds, so a change inside an `if` condition, an object
literal, a string or number `x || y` fallback, or an expression with another
call, a member, `instanceof` or `new` always reads `weakly_exposed`, and the
missing evidence says so.

**A condition collapsed to `true` or `false` needs a tested input on its other
side (#13726).** When the only difference between the old and new changed line
is a condition replaced by a bare `true` or `false`, in either direction (the
test of a conditional `c ? a : b`, the parenthesized test of an `if` or
`while`, the operand of `!`, or an operand of an `&&` / `||` chain or
parenthesized group that is itself in one of those positions), an `exposed`
result of any probe
family reads `weakly_exposed`, and the missing evidence names the condition
and the value an input must give it, unless a related test supplies the same
witness the dropped-operand rule above reads: a strong value assertion of an
oracle relation on the whole result of an owner call whose literal arguments
make the old and the new returned expression evaluate to different values.
The edit changes which code runs only for an input on which the condition was
the other value (ufo `typeof value === "string" ? value : JSON.stringify(value)`
becoming `true ? ...` is the same program for every string `value`), so an
exact assertion on any other input passes on both versions. Every family is
read, not only value seams, because the input side is needed however the
result is observed; a side-effect or field seam therefore never shows the
witness and always reads `weakly_exposed`. The condition must be one balanced
operand that names something; a literal condition, a span that cuts a string
or comment, a comparison operand (`x === true`), an operand of a tighter
operator (`a + true ? ...`) and an `&&` / `||` operand in a value position
(`return name || fallback.label`, which returns the operand's value rather
than its truth, so `name || true` changes the result for any input where the
operand is not exactly `true`) are not read (#18632 review). Nor is a
condition that may have a side effect. This includes ordinary and compound
assignments at any depth, optional calls such as `next?.()` (#18679),
increments and decrements, `new`, `await`, `yield`, `delete`, calls and tagged
templates (`++count ? ...` or
`if (it.next().done)` becoming `true` also drops the effect, so every input
can tell the versions apart); `typeof (x)` and `void (x)` are not calls.
A getter owner is not read: its inputs are receiver state, and a getter call
takes no literal argument, so the witness could never credit one. The
string-only query getter reader (RIPR-SPEC-0246, #18612) owns that shape.

**An added input-conditional alternative needs a tested input that activates
it (#17417).** When the new changed line is the old one with one inserted span,
and that span is either a plain string element of an array literal that a
search method reads (`some`, `includes`, `find`, `findIndex`, `findLast`,
`findLastIndex`, `indexOf`, `lastIndexOf`; for the four index-returning
searches only an element appended at the end, because a leading or middle
element shifts the position every later element returns, #18678), or one
whole appended
`.replace(pattern, value)` / `.replaceAll(pattern, value)` call, the change
alters the owner's result only for an input the added alternative matches:
`["./", "../"]` gaining `".../"` before `.some((p) => s.startsWith(p))` matters
only for an input holding `.../`, and an appended `.replace(/~/g, "&#126;")`
only for an input holding `~`. An exact assertion on any other input passes on
both versions, so an `exposed` value-seam result reads `weakly_exposed` and the
missing evidence names the added alternative and the activating text, unless a
related strong assertion of an oracle relation calls the owner with an
activating input. The activating text is the added element's content, a string
pattern's content, a regex body of literal characters (escaped punctuation
allowed, matched case-insensitively under `i`), or any one character of a
single literal character class; any other pattern (`/\s+/`, a range, a
quantifier) has no readable activating text and is never witnessed. The
witness is a read owner-call argument that holds the activating text; when an
argument is not a closed literal (a table row such as `t.input`, a variable)
or the call's arguments are not read, a test file that holds the activating
text outside its import and `require` lines also witnesses it, since a table
row may supply it. Owner calls whose arguments are all closed literals and
none holds the text are no witness. The withdrawn finding names no
changed-value target shape and withholds the repair packet: another exact
assertion on a tested input would not tell the versions apart. Only additions
are read: a dropped element or replace is observed by any tested input it
matched, which is a different witness. An element that is not a plain string
literal, an array that is returned or mapped rather than searched, an
appended call that is not a replace, and an added `&&` / `||` operand (the
#16969 rule) keep the ladder verdict. A callback search (`some`, `find`,
`findIndex`, `findLast`, `findLastIndex`) is read only when the callback is a
one-parameter arrow whose body is `X.startsWith(p)`, `X.endsWith(p)`,
`X.includes(p)`, `X === p` or `p === X`, with `X` a name or member path that
does not mention the element `p`: only then is the callback true for an
element just when the input holds it. A reversed test (`(p) =>
p.startsWith(s)`), a call on the input (`s.toLowerCase().includes(p)`) or any
other callback can let the added element win for an input that does not hold
it, where an existing assertion already tells the versions apart, so those
keep the ladder verdict. A loose `==` callback is not read either, because
coercion lets `p == s` with `s = true` match an added `"01"` it does not hold.
A value search (`includes`, `indexOf`, `lastIndexOf`) whose first argument is
a name or member path followed only by `trim` / `trimStart` / `trimEnd` and
case-changing calls (`s.toLowerCase()`) reads through the last case change
(#17589). An added element already in that case is activated by an input equal
to it in any case: `B` activates an added `"b"` there and `BETA` does not,
because the search compares the whole value. An added element in the other
case is never activated, since no lowered argument equals `"B"`. Any other
argument keeps the plain reading, since an input must still hold the element
for the search to find it, and a `fromIndex` argument can only skip it, except
when a negative `fromIndex` on a forward value search (`includes`, `indexOf`,
not `lastIndexOf`) shifts the search onto the appended element only: an input
whose evaluated search value matched a prior element in the old search window
(`elements[old_start..start]` with `old_start = (added_index + fromIndex).max(0)`)
but not the added element text credits the change there, using the argument's
`toLowerCase` / `toUpperCase` mode, not an unconditional fold (#19614). An appended replace widens
its activating set only where the earlier chain is read exactly (#17589).
Walking back from the appended call: a `trim` step keeps the set unless a
needle holds whitespace; a replace whose pattern matches a needle may remove
it and stops the widening; a case change keeps only needles already in its
case and folds the comparison (none left means never activated; a folded
comparison reads no text whose characters' lowercase and uppercase forms do
not map back onto each other, such as KELVIN SIGN `K`, which `toUpperCase`
keeps although it lowercases to `k`, #20052); an earlier
replace adds its pattern needles only when its replacement is a plain string
without `$`, or an arrow function whose body is a plain string (where a `$` is
literal text, #19614), that holds a current needle, compared case-sensitively unless the
folding comes from a case change or the appended pattern's `i` flag, and every
needle is one character, because a removal can join neighbours into a longer
needle (`axb` becomes `ab`), except for the one exact deletion-join shape: an
earlier replace whose replacement is empty and whose pattern is one literal
character, with no older replace or concat step left in the walk and case
flags agreeing on any cased text, widens each longer needle to itself plus
the deleted character inserted at each internal boundary, so
`s.replace(/-/g, "")` gaining `.replace(/ab/g, "X")` is activated by an input
holding `a-b` exactly as it is by one holding `ab` (#19614). A pattern that is one atom repeated with `+`
(`/;+/`, `/[xy]+/`) reads as the atom, and `\d` as the ten ASCII digits
(#19614). A replace whose pattern is one literal capture `(c)` and whose
replacement is a plain string whose only `$` tokens are `$1` for that capture
expands to the match text holding any one-character needle (#19614). A sticky (`y`) earlier replace whose pattern is one literal character and whose
replacement holds a one-character needle widens activation to inputs whose
whole value equals that character, not as a substring; when the chain has an
earlier step before that sticky replace or the sticky pattern's `i` flag
disagrees with the chain's folded state, the widening fails closed (#19614). A parenthesized
base `(s + "text")` or `("text" + s)` that joins a
plain string to the name puts that text in every result, so when the text
holds a needle every input activates the call; a text that holds none adds
nothing, and with a longer needle the join keeps the plain reading, except
for a suffix join `(s + "text")` reached through only trims and case changes:
the result then holds a longer needle exactly when the input does or ends in
the needle's head while `text` starts with the rest, so a literal input ending
in such a head activates the call (`(s + "b")` gaining `.replace(/ab/g, "X")`
is activated by `"a"`, not by `"A"` or `"a-"`; #20047). So `s.replace(/&/g, "&amp;")` gaining
`.replace(/;/g, "")` is activated by an input holding `;` or `&`: `"a&b"`
witnesses it and `"plain"` does not, and `s.toLowerCase()` gaining
`.replace(/A/g, "x")` is never activated. A base that is not a name or member
path, any other call, a sticky (`y`) pattern outside the start-match shape
above, an unreadable `$` replacement, a function replacement, a
multi-character needle after an earlier replace or an unreadable earlier
pattern stops the widening and keeps the plain reading (the appended needles
alone), never the ladder verdict. Those cases under-credit a test whose input
reaches the addition only through the earlier step. The widened reading (a
folded compare or needles added through the chain) holds only for the owner
argument at the position of the parameter the search argument or chain starts
from: in `f(s, t)` an `&` in `t` never reaches `s.replace(/&/g, ";")`, so it
activates nothing. Other arguments and the test-file fallback keep the plain
reading, and a base that is not a bare parameter name gets no widened credit.
The rule never credits.

**A conditional collapsed to one arm needs a tested input that enters the
removed arm (#17759).** When the only difference between the old and new
changed line is a conditional `c ? a : b` replaced by one of its arms
(`proto ? proto + input : input` against `input`, or against `proto + input`),
an `exposed` value-seam result reads `weakly_exposed`, and the missing evidence
names the condition and the removed arm, unless the conditional is the whole
returned expression (a one-line `return` or an expression-bodied arrow that
runs on every call) and a related strong value assertion (`exact_value`,
whole-object equality or snapshot) of an oracle relation reads the whole result
of an owner call whose literal arguments make the condition select the removed
arm, where the removed and the kept arm evaluate to different values. A call
that never passes the argument, passes one that selects the kept arm, or
selects the removed arm where both arms agree, says nothing about the change.
The condition's truthiness is read from a literal argument (a non-empty string,
a non-zero number or `true`); a condition, argument, return position behind a
guard, or enclosing expression the evaluator cannot decide is no witness, so
the rule fails closed. It only withdraws credit; it never adds any. The
missing evidence names the input that selected the removed arm only when the
owner's change is shown to be that one line: the file's whole diff is the one
replacement, or the owner holds one aligned replacement and every other edit in
the file is an aligned replacement outside it. It speaks about the changed line
only and does not say the arm is gone from the program: the arm may live on in
a changed callee, a sibling method or another file, or an earlier guard or a
default may already handle that input, and it says that the asked-for case is
then no use. Otherwise the arm may have moved to another changed line (a guard
above the `return`), so the line keeps its withheld credit and says that other
lines changed, without naming a removed arm or an input. In both cases no
missing discriminator is named, so no repair packet is offered: the only call
ripr could borrow for its target shape is one the related test already makes,
and it is not shown to tell the versions apart. The next step asks for an input
on which the versions differ and says the edit may be behavior-preserving when
there is none (#20257).

### Static limits

`static_limit_for_change` picks at most one limit, in order:
`dynamic_dispatch`, `metaprogramming`, `decorator_indirection`,
`mocked_module`, then `missing_import_graph`. `mocked_module` reads the
file-local mocks of every related test the mock collector selects
(`mock_paths_from_candidates`), including heuristic-only links. The limit
is appended to `missing` after the class is chosen.

A module mock is file-scoped (#17532): `vi.mock(...)` / `jest.mock(...)`
replaces a module only for the tests of the file that declares it, and a
runner setup file's mock reaches every test the config governs (it is
copied into each governed test's `mocks_in_file`). An inherited mock
affects the routes that load the mocked module and rule 8 for a changed
callee. It limits an owner (`add_inherited_owner_mocks`) only when it names the
owner's own module, when its specifier cannot be read, when the owner's file
imports the mocked module (statically or by a literal `import(..)` or
`require(..)`), or when it names a workspace module that the owner module's
import closure reaches or may reach, through a barrel for example. The
substituted value can then reach the assertion from an unchanged line. Its
presence alone does not limit an unrelated owner (#18083). One gap is
accepted: a mocked package that only another module imports is not named,
because a shared package sits below most of an app's modules.
An `exposed` finding under `mocked_module` is read twice more, once with only
the related tests whose file declares no mocks and inherits none that limits
the owner, and once with every related test and no mock paths. Both readings retain setup substitutions.
When both read `exposed`, the second reading is the finding, with a
`typescript_mock_scope:` evidence line naming the deciding unmocked files
and the mocked ones; otherwise the finding and its limit stand. The
deciding tests run independently of the other file's local mocks.
The rule only lifts a limit from a finding that is
already `exposed`: a weak or unknown finding keeps it, because a mocked
file's test may discriminate in a way static evidence does not see, and
rule 8 reclassifies to `static_unknown` before this reading. An imported
helper that calls `vi.mock` / `jest.mock` for the importing test file, a
`__mocks__` directory the runner applies without a call, and `automock`
are not read as mocks of the importing file, here or elsewhere. Actionability reads
`gap_state: static_limitation` before the `already_observed` branch
(RIPR-SPEC-0087 F10); RIPR-SPEC-0087 orders actionability only and says
nothing about the class.

A mock limits the owner only when it is on the owner's path (#17574). Before
the limit is chosen, a mock path is dropped when every related test file that
declares it resolves it to a workspace module that is not the owner's module,
that the owner's module does not import (directly or through other modules),
and that does not import the owner's module. Such a mock (a data source a
caller of the owner reads, say) replaces only an input; the owner's code runs
for real, so the finding keeps its own reason. Import edges are read from the
module source text: every single-line string literal starting with `.` or
`/`, and every one after `from`, `import`, `require` or `require.resolve`,
so static, side-effect, re-export and dynamic imports all count. The drop is
fail-closed: an unreadable or bare specifier, a mock rule 8's matcher would
pair with an owner import, a module without source, an unresolved relative
or alias-like (`@/`, `~`, `#`, `$`, `/`) specifier, any unresolved bare
specifier when tsconfig `paths` are not modelled or a config can remap a
specifier beyond them (a Vite/Vitest `resolve.alias`, a Jest
`moduleNameMapper`, `modulePaths` or `moduleDirectories`, an alias plugin,
`baseUrl`, or an unloaded tsconfig; `@data` can name `src/store.ts`), any
unresolved bare specifier whose last segment names the module sought (a bundler or
test-runner alias such as `@app/store` that tsconfig does not carry), a
computed, glob (`import.meta.glob`) or `require.context` load, and a walk
past 512 modules all keep the mock.

A mock of the package `server-only` or `client-only` is dropped as well, also
when runner setup declares it (#21410). Both packages export nothing, so the
mock replaces no value; tests declare it only to be able to import the owner.
A project that maps the name to a workspace file keeps the rules above.

**Rule 19. A `require()` of a CommonJS function export is that function
(#9181).** `module.exports = function (...) {}`, `module.exports = function
name(...) {}`, `module.exports = (...) => ...` and `module.exports = name;`
(a plain reference to one top-level function declaration) make the module's
whole export the owner, as `export default` does. A literal
`const f = require("<owner module>")` in a test file then binds `f` to the
owner, so a bare `f(...)` is an `ImportedOwnerCall` (or a `DirectOwnerCall`
when `f` is the owner's own name), and the observation guard reads `f` as the
owner (rule 7). The relation uses the same identity gates as the default-import
arm of rule 5: the specifier must resolve to the owner module, a body-local
declaration or enclosing binding of `f` shadows it, and a mock of the owner
module blocks it. One file-level gate covers both the inline and the
`module.exports = name;` forms: the masked file must assign `module.exports`
exactly once and use the identifier `module` in no other way (no alias,
`module?.exports`, `module[...]`, compound or update write, spaced or
line-broken `module . exports =`, `Object.assign(module, ...)`), and must not
be an `eval`/`with` file; a second, conditional or non-function assignment
therefore marks nothing. The `name` form also needs exactly one top-level
function declaration of the name that the file never writes, or (#20649) one
top-level `const name = (...) => ...` / `const name = function ...` and no
other top-level declaration, import or binding pattern that spells the name:
a `const` cannot be assigned again, so the binding is that function wherever
it is read. The file must spell that name only as the declaration, the
exported value, a callee or the object of a member access; a file that
hands the function on as a value (an argument, an alias), or gives the
exported function another value under its own name
(`name.name = name.bind(null)`, `name['name'] = ...`,
`Object.defineProperty(module.exports, 'name', ...)`), keeps the
reading it had before, where its named bindings relate and the whole-module one does not. A `let` or `var`,
and a `const` whose initializer is a call, a conditional, a parenthesized or
cast expression or another name, keep the refusal. A test binding
declared with `let`/`var` that the test file writes again is not a
`require()` of the owner. `require()` of an ES module's `export default` stays
a namespace object, not a call. Files that read the module object
another way are refused on purpose: `require.main === module`, UMD
`typeof module` guards, `require.main.exports`, `require.cache` and
`process.mainModule` all make `module.exports` unknowable, as do
`arguments`, a `require` that is not called directly (`const r = require`,
`require['main']`), bracket access on `process` and the string `'module'`.
Three reads are not routes to the module object and are read as blank by the
gate, by their parsed spans (#20506), and so is a regular expression (#23409). The first is text that is only text: the
string and template literals of an error's or `console`'s arguments, of an
equality comparison, of a `case` and of a returned value (`throw new
TypeError('wrong number of arguments')`, `return 'arguments'`). A key
(`f['arguments']`), an argument of any other call and a returned `eval` stay
visible, and so does all text in a file that names `caller`. An `arguments` reference inside a
non-arrow function is that function's own object, not the CommonJS wrapper's,
so only module-level `arguments` (and arrows there) refuses; a file that names
`callee` or `caller` keeps the refusal for every `arguments`, since sloppy
`arguments.callee.caller.arguments` walks back to the wrapper. `module.exports`
passed whole as a call argument (`populate(module.exports, codes)`) hands the
callee the exported value, which it can decorate but not replace.
The same gate makes one top-level `const` the module's whole export
(#22713): `module.exports = codes;` with `const errors = require(...)`, and
`export default codes;` with `import errors from ...`. The test then reads the
constant under its own name for it, as with a named export. A destructured
`require` (`const { A } = require(...)`) is not followed. A constant that may
be a function is left out: another binding, a function chosen by an operator, or
the result of a call that takes one, since `wrap((x) => x * 3)` may drop its
argument.
An object that is the whole export without a name (#22714), `export default
{ ... }` or the one `module.exports = { ... }`, also in parentheses or a type
assertion, is read the same way under the owner name `default`. A line inside
a function of a `module.exports` object keeps that function as its owner. An
object that only lists names (`{ add, sub }`) has no owner, as `export { add,
sub }` has none, and neither has one with a key that the module writes again
(`module.exports.A = ...`). An object in a tool's own settings file
(`vite.config.ts`, `.eslintrc.js`) stays without a finding: the tool reads it
and no test imports it.
A quoted string of two words or more that holds only letters, digits, spaces
and sentence marks (`'too many arguments.'`) is no use of the module object,
so it does not refuse the file.
A body that declares the exported name itself holds another variable, so no
write there reaches the export (#22675): fastify's `function fastify (options)
{ const fastify = { ... } }` stays the whole export. This covers a parameter, a
declaration directly in a function body, and a `let`, `const` or class directly
in a block. A `var` or a function in a block also binds outside it, and every
other form keeps the refusal.
The gate must hold on two masks, the regex-aware one and a division-only one,
so a `/` the regex heuristic misreads (`t! / 2`, `a = {} / 2`) cannot hide a
write. A named import or member of a function export (`const { triple } =
require(...)`, `k.triple`) is a property of the function, not the owner.
One that the file sets to the function itself is the owner, see
[a whole export under its own name](RIPR-SPEC-0243.d/23409-own-name-export.md).
The gate text keeps other strings, templates and regex literals visible beside
the two masks, so a string spelling `module.exports = x` refuses the file (fail
closed). Known limits: a default binding of a function export (`const { default: f } = require(...)`, and an ES `import f from` of the same module, which the adapter cannot tell apart) is refused rather than credited; overload-style repeated `function name` declarations and any `require.resolve` use refuse the file.

Amended 2026-11-18 (#15092): `module.exports = Name;` of one top-level class
declaration makes the class the module's whole export in the same way. A
literal whole-module `require` (`const`, `let` or `var`, any local name) of
the owner module then binds the class, so `new Local()` constructs it and its
instance methods and constructor relate through the receiver (rule 5's
receiver reading). The class is read as the whole export only when the file
gate above holds and the name provably still holds the class: exactly one
file-level declaration of the name, no write to it anywhere in the file, and
no named export beside it (`module.exports.Name = ...`, `exports.Name = ...`,
any `exports.` or `exports[` spelling) and no property added to the class
binding (`Name.Name = Name`, `Name['x'] = ...`, `Object.assign(Name, ...)`,
`Object.defineProperty(Name, ...)`), which a named `require` would read. A
class exported both ways keeps its named-`require` reading. A named `require` of a whole-export class
(`const { Name } = require(...)`) reads a property the class does not have and
is not related. A default-named binding (`const { default: Name } =
require(...)`, ES `import Name from` of the CommonJS module) is refused as for
a function export, and a `require()` of an ES default class stays a namespace
object. Amended 2026-12-12 (#19460): a plain write of one other property
leaves both readings alone and is allowed, on the class binding
(`Name.version = 1;`, `Name.create = function ...`) and on the export object
(`module.exports.Other = Other;`): `require()` still returns the class. The
property must not be the class's own name, `prototype`, `__proto__`,
`constructor`, `default` or `__esModule`, and the write must be a plain `=`
on a one-property chain; a read (`module.exports.other()`), a compound write
(`Name.count += 1`), a deeper chain (`module.exports.prototype.total = ...`)
or a bracketed key keeps the class out of the whole-export reading as
before. A `let`/`var` local the test file writes again, a re-declared `var`,
and a binding of the local in a `describe` body, a hook or the test body
(including a `class Local {}` declared there) are not the class.

Amended 2026-11-25 (#16252): an inline `module.exports = class Name { ... }`
is the same whole export. Its methods are owners (before, a changed method
produced no finding at all), and while the file gate above holds and the file
adds no named export beside the class (no `exports.` or `exports[` spelling)
they relate through a whole-module `require` exactly as the declared form
does. Otherwise the members stay owners but lose the class name: a class
expression's name binds only inside its body, so no named import or same-file
construction reaches them. A static method of a whole-export class (inline
or declared) relates through the whole-module `require` binding
(`Local.method()`), never through a named binding, which reads a static
property of the class. An instance field of an inline class shadows the
prototype method of the same name for sibling calls, as for a declared class.
Amended 2026-11-26 (#16349): an anonymous `module.exports = class { ... }`
and an anonymous ES `export default class { ... }` are default exports like
their named twins, reached under any local name, so a missing class name is
no reason to withhold the relation. Their members carry the class name
`default` (the ES class's runtime name; a reserved word, so no same-file
construction or static call can spell it) and relate through the whole-module
`require` or the default import respectively; their instance fields are keyed by
the same name, so a field (a computed one included) still shadows a method a
sibling calls, and two anonymous default classes in one file repeat it. Every
other gate above is unchanged (a named import or `require`, a default-named `require` of the
CommonJS form, and a named export beside the inline class stay unrelated).
Before, both read `no_static_path`. Named property
exports of a class expression (`exports.Name = class ...`) and `const Name =
class ...; module.exports = Name;` are not read.
Amended 2026-11-26 (#16365): TypeScript's CommonJS syntax reads as its
compiled twin. `export = Name;` is `module.exports = Name;`: one such
statement naming an identifier, with no ES export statement beside it, is the
whole-export target, and every gate above applies unchanged except that the
file must hold no `module.exports =` write (a file with both forms is
refused). In a test, a value `import x = require("<literal>")` is `const x =
require("<literal>")`: the same default-named namespace binding, under the
same ambient-`require` and member-mutation gates, so a whole-export function
or class relates through the local and a member is read off it
(`x.name(...)`, `new x.Name()`). A type-only `import type x = require(...)`
and the entity-name forms (`import x = Ns.y`) load nothing and record no
import. An ES `import Name from` of an `export =` class stays refused, as for
its `module.exports` twin. A CommonJS barrel (#15284) reads both forms the same
way: `export = require('./x')`, or `export = local` of an `import local =
require('./x')` or `const local = require('./x')`, forwards the whole module,
and an `export =` beside a `module.exports =` write is a second whole write,
which refuses every edge from that barrel. Before, both sides read `no_static_path`. An
inline `export = class { ... }` or `export = function ...`, and a class
merged with a same-named `namespace` (two file-level declarations of the
name), are not read.
Amended 2026-12-09 (#18084): a CommonJS package entry may alias its
exports. The one statement `exports = module.exports = <value>;` is the whole
write and also points the bare `exports` at the new value, so a later bare
`exports.NAME` write is a named export of the entry (after a plain
`module.exports =` it lands on the orphaned object and stays unread). A whole
write `module.exports = Object.assign(<value>, { NAME: ..., ... })` exports
each literal key of the later object arguments, when the file never binds or
writes `Object`; a non-literal later argument or a spread may hold any key and
refuses every edge from that entry. A class barrel hop follows a whole-module
`module.exports = require('./x')` forward the way it follows a named edge.
Amended 2026-11-26 (#16366): when the whole export is one identifier
(`module.exports = name;` or `export = name;`) and the file gate holds, every
other top-level function of the file is no property of it unless the file
adds one, so a named binding (`const { f } = require(...)`, `require(...).f`)
or a namespace member (`lib.f`) of such a sibling reads `undefined` and is not
related, as for a member of the export itself. The sibling keeps the named
reading when the file may add the property: any `exports.` or `exports[`
spelling, any ES export statement, a member written onto the export name or
an `Object.assign` / `defineProperty` onto it, a second file-level
declaration of the name (a merged `namespace`), any use of the name other than
its declaration, a call or construction and the whole-export write (an alias
may add the property), or an export that is not a declared function or a
declared class without heritage, static member or static block (`const api =
{ total }; module.exports = api;` carries the sibling from the start). Before,
such a binding related as `exposed`.
Amended 2026-11-27 (#16369): CommonJS export writes are same-module entries,
as ES export statements are, so a test of an export that calls a private
helper relates to the changed helper (`module_entry_call`, never more than
`static_unknown`). An identifier-valued property of an object whole export
(`module.exports = { other, run: other }`) is a named entry under its key;
`exports.NAME = local` and `module.exports.NAME = local` are named entries
when no whole write replaces the export, and `module.exports.NAME` written
after the one whole write adds a property to it; `module.exports = local`,
`export = local` and an inline `module.exports = function NAME() {}` or
arrow are a whole-export entry, bound by `const x = require(...)`, kept only
when the owner side proved that function is the whole export. A file with an
ES export statement, more than one whole write, a `module.exports =` write
the top-level statements do not account for, a computed `exports[key]` write,
a spread or computed key in the object export, or the export object passed to
a call (`Object.assign(exports, ...)`) has no CommonJS entries; a property
written more than once (`exports.run = a; exports.run = b;`) and a local the
file rebinds are no entry. A barrel that re-exports the module continues
its entries as it does an ES module's; since #20609 the export's own calls of
imported bindings are cross-module edges too (rule 2). A
method of a whole-export class is not an entry, as for an exported ES class.
Amended 2026-12-09 (#17783): an inline `exports.NAME = function () {}` or
arrow (also `module.exports.NAME =`) is a named entry under `NAME` too,
under the same whole-write rule, so the private helpers and module values it
reads relate to the tests that call it (`static_unknown` at most). A slot
written more than once, a name already taken by a declared function or a
binding the file rebinds is no entry.
Amended 2026-12-10 (#17992): a named binding or namespace member `N` reads
the value the module exports under `N`, so it relates to a top-level
declaration named `N` only when every top-level write of the slot binds it to
that same identifier. Any write of another value rebinds the slot: an object
whole-export entry (`module.exports = { price: flat }`, an inline function or
arrow, a method or getter, a conditional), `exports.N = ...`,
`module.exports.N = ...`, a literal `exports['N'] = ...` or a chained
`exports.a = exports.b = ...`, whatever the order of the writes. A chain
stops at a compound inner assignment (`exports.price = (exports.cost ||=
price)`): its value is the slot's combined value, not its right side, so the
outer slot is rebound (#19408). In an ES
module, `export { local as N }` with another local, and `export { x as N }
from '...'`, rebind `N`. The declaration then reads `no_static_path` from such
a test, as a whole-export sibling does. Before, the relation matched the
imported name against the declaration name and read `exposed` while the test
called the other function. Spreads, computed keys, `Object.assign` /
`defineProperty` writes and writes inside functions or branches are not read
for this rule. Two writes never rebind: a type-only export (erased), and a bare
`exports.N` write once `module.exports` is reassigned and `exports` is not
re-pointed (it reaches an orphaned object). In an ES module, a declaration also
exported under another name (`export { price as raw, flat as price }`) is not
marked `commonjs_whole_function`, but the rebound public names are still
recorded on the owner so a test that imports `price`, reads it as a namespace
member or takes it from a dynamic import does not credit `function price`,
while `import { raw }` keeps the alias paths, through a barrel too (#19408). An inline
export (`exports.N = function ..`) is the value of its own slot, so `N` reaches
it whatever else the file declares (#23588). Not when the file may write the slot
again: `.N =` stands twice, on any object, or `exports` or `module` stands where
it can get another name (`const e = exports`, `f(exports)`, `exports[key]`,
`app = exports = ..`), or a new whole export stands after it or leaves
`exports` at the old object.

**Rule 21. A method decorator that passes the original result through
lends `exposed` to the decorated method's tests (design decision, #10189).**
A changed line inside `D(target, key, descriptor)` is reached by no test
that calls `D`, because tests call the class the decorator is applied to.
The `decorated_method_call` relation links the decorator owner to the tests
of each method it decorates. Unlike `module_entry_call`, it may lend
`exposed`, because the decorated method's call result *is* the wrapper's
return value. That is only true under all of these conditions, and any
other shape keeps today's `decorator_indirection` limit (`no_static_path`
or `static_unknown`, never `exposed`):

1. `D` is a function declaration with a `descriptor` parameter that
   assigns `descriptor.value = function (...) { ... }` once, and the
   changed line is the wrapper's final top-level `return`. Statements
   before it are plain expression statements: no earlier `return`, `throw`,
   `if`, loop, `try` or `await`, so the return runs on every call. The
   decorator body itself has only variable declarations and expression
   statements: a `return` of a replacement descriptor, outer control flow,
   `Object.defineProperty` and `Reflect` use all refuse. The original is
   captured with `const` (a `let` or `var` capture can be rebound before the
   wrapper is installed), and no wrapper parameter reuses its name.
2. The returned expression is the original's result and nothing that can
   replace or discard it: exactly one `original.apply(this, ...)` or
   `original.call(this, ...)`, combined only by `+` or `-` with literals or
   wrapper parameters, through parentheses and `as` casts. A wrapper that
   returns a cached or stored value (`return cache.get(n)`), a sequence
   (`return (original.apply(this, args) + 1, 99)`), an array, a logical or
   conditional expression, or a second call keeps the old reading.
2a. **Memoizing wrapper (amended 2026-11-08, #13657).** The one cached
   shape admitted is the memo idiom whose cache can only ever hold what its
   `set` computed:
   `if (!cache.has(k)) { cache.set(k, <flow>); } return cache.get(k);`
   (braces optional; `as T` and `!` on the return allowed). Every call then
   returns `<flow>` evaluated for its key, so an edit to the `cache.set`
   line reaches the decorated method's result, and that line, not the
   `return`, is the observed line. Conditions: `cache` is a decorator-level
   `const` initialized by an argument-free `new Map()` (type arguments
   allowed) and named nowhere else in the decorator (no prefill, `clear`,
   `delete`, export or escape); the key `k` is one plain wrapper parameter,
   spelled identically in `has`, `set` and `get`; `<flow>` meets condition 2
   and the original call passes only `this` and plain identifiers, so it
   cannot rebind the key; the wrapper body is exactly the guard and the
   return, with no `else` and no other statement in the guard; the
   `cache.set` statement sits on one line of its own, after the `if` line
   and before the `return` line (on a shared line, `if (true) cache.set(..)`
   would disable the memo without changing any result); and every wrapper
   parameter is a plain identifier with no default and there is no rest
   parameter (a default closure could rebind the key while the original
   runs). `Map` must be the global constructor. That is screened, not
   proven: the file must be an ES module (it contains `export`, so it is
   strict and no sloppy `this` reaches the global object), the word `Map`
   appears nowhere else in it (no import, local class or binding), and it
   holds no backslash (no `\u`, `\x` or octal escape) and none of the words
   `eval`, `Function`, `constructor`, `globalThis`, `window`, `global`,
   `self`, `Reflect`, `fromCharCode`, `prototype`, `__proto__`,
   `getPrototypeOf`, `setPrototypeOf`, `getOwnPropertyDescriptor(s)` or
   `arguments`. Deliberately obfuscated replacement of a built-in, in this
   file or another module, is outside the static model, as it already is
   for the pass-through rule's `original.call`; the screen refuses the
   spellings that ordinary code would use. A `WeakMap`,
   a `let` cache, a prefilled or shared cache, a mismatched key, or a
   combined return (`cache.get(k) + 1`) keeps the old reading.
3. The decorator is applied as a bare `@D` (or an import alias of it) on
   an ordinary instance method that is the only decorator on that method,
   in a class whose methods the owner relation can name, including
   `export default class Name` (#10314). A decorator
   factory (`@D(3)`), a stacked decorator, a class, property, accessor or
   parameter decorator, a static method, and a decorator that also assigns
   `descriptor.get`, `descriptor.set` or `descriptor.writable` keep the old
   reading. A class with an instance field or accessor of the method's name,
   a computed field, a `this.<method> = ...` assignment or a `this[...]`
   access also keeps the old reading, because the own property hides the
   prototype wrapper.
4. A test reaches the method by the existing `class_method_call` identity
   gates. The assertion must be a strong exact oracle of the whole call
   result, so the same exactness rules as a direct return-value owner apply.
   The asserted call must be on a receiver of the decorated class
   (`new Ledger().add(...)`, or `x.add(...)` with `const x = new Ledger(...)`
   in the test), spelled with any constructor name the test legitimately
   has for it: the class name in the same file, a named-import alias
   (`import { Ledger as Book }`), or a default import's local name; a name
   the test body or an enclosing scope rebinds constructs something else: an assertion on another class's same-named method sees
   nothing of the decorator; a callback parameter that reuses the receiver's
   name (`(l: Other) => ...`, `l => ...`) is a different binding and refuses.
   On the return line only decorated-method tests lend reach: an ordinary
   exported caller's assertion never credits it. A test that replaces the method
   (`ledger.add = ...`, `Ledger.prototype.add = ...`, `spyOn(l, "add")`,
   `defineProperty(l, "add", ...)`) bypasses the wrapper and earns nothing.
   The relation is admitted only when no test calls `D` itself.
5. Tests of every decorated method count; a decorated method nobody tests
   is not a path.

Negatives pinned by tests: a memoizing wrapper outside condition 2a
(prefilled, `let` or leaked cache, mismatched key, extra flow, a rebound or
patched `Map`, an escape, dynamic evaluation, a constructor or prototype
route, global-object access or `arguments` in the file, a non-module file, a
defaulted, destructured or rest wrapper parameter, a split `set` line, a
`set` sharing the guard's line), a wrapper with a
conditional return, an `await`ing wrapper, a side-effect-only change
(`calls.push(key)`), a factory decorator, a stacked decorator, and a
`@D` that resolves to a different function than the owner.

Decision record: the alternative was to widen `module_entry_call` for
decorators, which can never be `exposed` and so cannot clear a
discriminated row. A narrow kind with these conditions is reversible
(deleting the relation restores the old reading) and fails closed on every
shape it does not match, which the actionability rule requires.

**Rule 22. A member of a literal `require()` is a named import (#9188).**
`const f = require("<module>").f` (also `var`, a renamed local, and the
string-key spelling `require("<module>")["f"]`) picks one export out of a
CommonJS module, so it records the import `const { f } = require("<module>")`
records: source `<module>`, imported `f`, local `f` (or the rename). A call
through the local then relates by rules 5 and 7 as the destructured form does.
Only a plain member of a call to `require` with a string-literal argument is
read: a call on the member (`require("./lib").make()`), an optional chain, a
computed key that is not a string literal, a deeper member (`.a.b`), the
`.default` member (a native CommonJS module has none) and a dynamic
`require` argument record nothing and keep the old reading. The identity gates
of rule 5 still apply (the specifier must resolve to the owner module, the
imported name must be the owner's name, a shadow or a mock blocks it), and a
member read off a function export (rule 19) is a property of the function, not
the owner.

A member picked off a `const` namespace binding is the same import (#10447):
after `const lib = require("<module>")`, `const f = lib.f`, `const f = lib["f"]`
and `const { f } = lib` record source `<module>`, imported `f`. The namespace
must be a `const` declared earlier; a `let`/`var` namespace, an alias of the
namespace (`const again = lib`), a call on the member, an optional chain and a
deeper member record nothing. A namespace whose members the file may replace
(`lib.f = stub`, `lib["f"] = stub`, `delete lib.f`, or any use of `lib` beyond
reading a member or destructuring it, such as `Object.assign(lib, stubs)`,
`const alias = lib` or `{ lib }`) no longer holds the module's export
there, so members read off it record nothing.

A file-level `let { digest } = cryptoJS` or `const` equivalent also
binds the same-named export of `import * as cryptoJS` (#18985). The first
statement of a file-level `for (let type of ['js', 'node'])` loop may
instead select `type === 'js' ? cryptoJS : cryptoNode`. Both arms must
run over the literal string list and both must name ES namespace imports.
The selected export must resolve to the called declaration. A private
function with the same name as a renamed or forwarded export gets no
call credit. Writes to the picked name, shadowing, opaque
code, computed keys, defaults, rest and renamed bindings withhold this
reading. A tagged loop also refuses a reassigned selector, a body that
can skip iterations, or a test callback that reads the selector or uses
one selected member to guard another. A loop test on a selected member
can skip a later call when its body exits the callback. A counted loop
over a selected value's length alone does not do so. A guarded sibling registration
supplies no member credit. A bare use of a selected
module value, including one forwarded through a bounded re-export chain,
relates as `ModuleValueUse` without oracle credit.

A loop that runs one suite over a table of namespace imports calls each
module's export (#13592, unjs/ohash `test/crypto.test.ts`). With
`import * as cryptoJS from "<module>"`, a file-level `const impls = { js:
cryptoJS, node: cryptoNode }` (or `{ cryptoJS }`, or `[cryptoJS, cryptoNode]`)
and `for (const [name, { digest }] of Object.entries(impls))`, a bare
`digest(...)` in a test the loop registers is `ImportedOwnerCall` of
`digest` in each listed namespace's module, as `cryptoJS.digest(...)` would
be, and module-entry reach continues from it. `Object.values(impls)` with
`{ digest }`, and an array table iterated directly, are the same. Refused:
a table value that is not an identifier, a table naming no namespace import,
an exported table (another file could swap an entry), a table name mentioned
anywhere in the file except as the argument of `Object.entries(` /
`Object.values(` or the iterable after `of` (so no write, alias or call can
swap an entry), a table a describe or loop level re-declares, an `Object`
the file binds or imports, a `var` or `let` loop binding (one shared or
reassignable binding), a renamed, defaulted or rest destructure
(`{ digest: run }`), an `await` loop, and a body-local declaration of the
name. Every iteration must register the same tests: the path from the loop
to its tests (the loop body and `describe` / `context` / `suite` callbacks)
holds only call statements with a bare identifier callee
(`describe.only`, `describe.skipIf(c)` and `it.each` are refused) and
blocks, with no `if`,
`switch`, `continue`, `break`, `return`, `try`, label or `cond && it(...)`,
and no declaration (one can carry per-iteration state), and no test body,
registration argument after the title (Vitest's `it(name, { skip }, fn)`),
or argument of a call that takes no title (a hook's
`beforeEach(skipUnless(supported))`) reads another loop binding:
the `Object.entries` key or another destructured member (`{ digest,
supported }` with `if (!supported) return;` refuses `digest`). A suite or
test title may read the key. A nested or defaulted member pattern refuses
the loop. `as const`, `satisfies` and other type-only wrappers around the
table literal keep it; a repeated key or a `__proto__` key refuses it.
The binding is recorded on the test's
scope binding as `namespace_member_of`; file-fact schema 14 carries it.

Two bindings this rule and the destructured form share are refused (#10401).
A test file that binds its own `require` at top level (`const require = ...`,
`function require() {}`, also a block-level function, which hoists in sloppy
CommonJS) is not calling Node's loader, so no `require()` call in it records an
import; `createRequire(import.meta.url)` keeps its reading wherever its import
sits. A
`let` or `var` binding that the file assigns to again
(`let s = require("./lib").s; s = other;`) may no longer hold the export, so it
records no import. A `const` binding cannot be reassigned and is unchanged.

A `var` binding that another file-level declaration re-declares records no
import either (#14088): after `var { f } = require("./lib")`, a second `var f`,
a `function f() {}` or a function a sloppy block hoists leaves `f` holding
whichever value was written last, which the scan does not order. Two
`require()` declarations of one name are both still recorded; a class relation
that needs one module refuses a local two records bind differently.

A class imported by a named `require()` is the owner's class for rule 5's
receivers (#14088). `const { Cart } = require("./cart")` (also the renamed,
member and `let`/`var` forms above) declares a file-level binding named like
the import's own local; that binding is the import, not a rebind, so
`new Cart()` constructs the owner's class and a method called on the receiver,
or the constructor itself, relates as it does for `import { Cart }`. A binding
of the name in a `describe` body, a hook, a parameter or the test body still
shadows it, a file-level class of the same name without the import stays
unrelated, and a whole-module namespace (`const shop = require("./cart")`,
`new shop.Cart()`) is not credited, because its members can be replaced.

A test registration picked off a whole-module `require()` namespace is a named
runner import too (#10477): `const runner = require("node:test"); const test =
runner.test;`, `const { test } = runner;` and the single-declaration form
`const runner = require("node:test"), test = runner.test;` record the import
`const { test } = require("node:test")` records. Declarations are extracted one
at a time, so a separate pass carries the namespace across them. It requires
exactly one top-level declaration of the namespace, a `const` pick declared
after it, and that every other use of the namespace in the file is one of the
qualifying picks: `runner.test = stub`, `runner = other`, an escaped `runner`, an
alias (`const again = runner`), an optional chain, a computed key, a default or
nested pattern, and a pick whose local the file writes refuse every pick. The
runner-source and shadowing gates of rule 5 still decide whether the resulting
import is a known registration, so a non-runner module's `helpers.test` stays
unrelated.

The pick is conservative on purpose (#10477 review). `.default`, computed,
nested, defaulted and rest picks are not read, and neither is a member that is
not an active registration root: `runner.xit` or `{ xdescribe: describe }`
renamed into an active-looking local would pass the local-spelling extraction
guards, so inactive members never become a pick. The namespace must be declared
once and every other use must be a pick declared after it (a forward pick, a
direct call, an alias, an escape, a tagged or interpolated use, `delete`,
`Object.assign`/`defineProperty` or a call through it refuses every pick). The
picked local must be declared before any use, never written (wrapped targets,
member assignment, update, compound and loop targets included) and only called,
optionally through a member chain. A file that can reach a name without
spelling it (`eval`, `with`, an identifier escape) reads nothing.

**Rule 23. A Playwright fixture that constructs a class is that class's
receiver (2026-10-26, #9619).** `const test = base.extend<{ cart: Cart }>({
cart: async ({}, use) => { await use(new Cart()); } })` hands every `test("...",
({ cart }) => ...)` a fresh `Cart`, which reads as `const cart = new Cart()`
in the registration's scope: a call through `cart` relates to the class's
methods as rule 5's receivers do. It applies only when all of these hold, and
otherwise the parameter stays unresolved as before:

- `base` is the local name of `test` imported from `@playwright/test`, and
  the file has exactly one `.extend` call, no `mergeTests`, and no use of
  the extended `test` beyond calling it and its registration members
  (`describe`, hooks, `only`, `skip`, `fixme`, `step`, `slow`): a `use`
  override in any spelling (`.use (`, `["use"]`, a template key), an alias, a wrapper call, a
  re-export or a template tag withholds, and so does punctuation directly
  after the word in a comment or title;
- the extended `test` is declared once and never reassigned;
- the `extend` argument is one object literal of plain `key: function`
  entries (no spread, computed key, method shorthand or `[fixture, options]`
  tuple) and the fixture's function is `async ({}, use) => { await
  use(new Cls(<literals>)); }`: an empty first pattern, a plain `use`
  parameter, one awaited statement, a class named by a plain identifier and
  string, number, boolean or `null` literal arguments;
- the registration is a call of the extended `test` itself, not `test.only`
  or another member (a skipped registration that destructures the fixture
  withholds the name file-wide), and its callback's first parameter destructures the key
  with a plain identifier (`{ cart }` or `{ cart: basket }`), with no
  default and no nested pattern;
- nothing else in the file writes or redeclares that name (a hook taking
  the same fixture counts) or rebinds the class, by rule 5's receiver checks.

A fixture that does more than construct (a second statement, a dependency
on another fixture, a factory call, a statement that seeds the instance), a worker-scoped or
`auto` tuple, an override with `test.use` (any spelling), and a merged or twice-extended
test leave the parameter unresolved: the instance the test sees may not be
the fresh one the constructor builds.

**A change the tested inputs cannot show earns no exact credit (#18936,
#20427, #20428, #20429, #21000).** This is the last question before `exposed`,
asked after every rule that reads a shape of its own. When one replaced line
lies inside a module-level function, ripr runs the old and the new version of
that function on the inputs that the related assertions write. The finding reads `weakly_exposed` when all of these hold:

- every assertion of every oracle-eligible related test is read, a weaker one
  beside the exact one included, and the expression it observes has the same
  value on both versions;
- at least one of them calls the owner;
- those test files call the owner nowhere else in a way that may be a check
  ripr did not judge (`const verify = expect; verify(f("x"))`), and do not
  hand it on under another name (`const g = f`). A call is judged by its place,
  not its text. A call whose value a name holds (`r = f(3)`, `const run = (n) =>
  f(n)`) is harmless only when nothing else takes it and each use of that name
  in its block is judged. A value that a runner callback returns is dropped;
- no other test file loads the owner's module, or a file that exports the owner
  again or calls it, and names the owner, a name either file gives it (`export
  const h = f`, `export { f as h }`), or a module-level declaration that calls
  it (`function g(n) { return f(n) + 1; }`). Callers of callers are followed
  through named, default and whole-module imports, and through packages and
  path aliases of the workspace. A module object that a file copies onto an
  object it exports (`Object.assign(toolkit, compat)`) gives a test only the
  names the test writes, or all of them where it lists the members
  (`Object.values(toolkit)`) (#21242). A module that uses the owner in a statement
  without a name (`app.get("/", () => f(1))`) counts for every test that loads
  it. Those test files do not use such a name outside a judged expression
  either. No test file loads a file that discovery leaves out, such as a
  build, and there names the owner, a caller or a name no file that was read
  has, or lists the members. None does that with a relative path that it completes as it runs
  (`` import(`./${name}`) ``), and none loads a `.vue`, `.svelte` or `.astro` component,
  itself or through another module. A quoted `"."`, `".."` or `"..."` that
  nothing loads is text, `"dist/index.js"` stands for an index file of `dist`
  alone, and a `*.test-d.ts` or `*.spec-d.ts` file runs nothing. Not followed is a path with no quoted start
  (`require(file)`, `path.join(..)`). Not followed are an alias that only a
  Vite or Vitest configuration gives, a directory whose `package.json` names an
  entry other than its index file, a global set by a file no test loads by
  path, and a whole module handed on by CommonJS (`module.exports =
  require("./g")`, `exports.u = require("./g")`). Credit stays, wrongly at
  times, for a caller that the test mocks, for a function of the same name that
  the test takes from another module beside an export of the caller's, for `it.skip.each(..)` and tests
  skipped on a condition, and where the callers are too many to follow. A test
  file that only runs the caller (`g(5);`) and checks nothing it names does not count where no file that holds the owner or a caller can fail
  on the value: none calls another function, reads a member or an index, takes
  a value apart, uses `new`, `in` or a template, or throws. Neither does one that replaces the owner's module with a
  mock made only of literals and mock functions (Vitest does not mock what a
  source file loads by `require`). A relative path names the one file it leads to, also where others
  share its name. What stands in `it.skip(..)`,
  `describe.skip(..)`, `test.fixme(..)`, `xit(..)` and the like never runs and does not count,
  unless the file gives such a word a meaning of its own. For rule 18, neither does a
  test that starts by skipping itself (`t.skip("why")`), nor a test that runs the owner beside assertions that always pass
  (`expect("a").toBe("a")`, #21629) and calls nothing else. Rule 18 asks this last question too, except beside a tested
  caller, where it reads `static_unknown` (Tested callers, #21048);
- some input near a tested one gives different values on the two versions.
  Where the changed line reads a missing value (`a ?? 7`), the call without
  that argument or member is such an input. A rewrite that changes no result
  finds none and keeps its class.

`expect(f("abc")).toBe(false)` for a list that gains `"c"`,
`expect(pick(5, false)).toBe(false)` for `x > 5 && enabled` made
`x >= 5 && enabled`, and `expect(slugify("abc")).toBe("abc")` for a changed
`lowercase` default all pass on both versions. The finding names a call that
tells the versions apart, with both results.

The reading covers literals, operators, templates, arrays, objects,
destructuring, defaults, `const` and `let` locals, `if`, `switch`, `for`,
`for..of`, `while`, callbacks, other functions and constants of the same
file, common string, array, `Math`, `Number` and `Object` functions, and
regular expressions without lookaround or back-references, over ASCII text.
In the test it follows locals, module constants and table rows. A call of
`Boolean(...)` is read like `!!(...)` (#21991). A file that writes, declares,
renames or patches a built-in, or imports a local module for its effect
alone, is not read. Where the reading grants credit for one written call
(#22276, #22299), it uses no named built-in but `Boolean`. Everything
else ends the reading and the class stays as it was: an import the function
uses, `this`, `new`, `throw`, a clock or random number, module state that is
written or exported, state that a returned function keeps between calls, a
test file that mocks the module, rebinds the function
or replaces a built-in the reading used, an expected side that is not
written down, and an identity matcher on an array or object. One reading has
one work budget for both versions, all assertions and all inputs. A step, an
item copied, sixteen characters built or compared, and a step of a regular
expression each spend from it, and calls and nested values have a depth limit
of their own. A loop that never ends or a list that doubles in it spends the
budget, ends the reading and leaves the class as it was. The rule only withdraws credit. Owners:
`typescript/version_run.rs`, `typescript/classifier/unseen_change.rs` and
`typescript/classifier/owner_mentions.rs`.

A test file reads the same as its plain ASCII form when it has other letters
in a comment, a title or a string no check reads, non-ASCII spaces in its
code, or Windows line ends (#22251).

**Rule 24. A change that moves two field values on one line is not witnessed
by a read of a third, untouched field (#14814, #14857).** When a `return`
line builds a literal of simple `key: value` fields and two or more values
differ from the removed line, the change cannot be reduced to one changed
field. A strong assertion whose outermost plain field read off the owner's
result names a field the edit did not change (`f().timeout` while `retries`
and `verbose` moved) reads a value the change never touched, so it cannot
witness it: the finding drops to `weakly_exposed` with the observation
unconfirmed, not `exposed`. A read that names either changed field
(`f().retries`, `f().verbose`), a path that reads through a changed field
(`f().retries.n`) and a whole-result assertion (`expect(f()).toEqual(...)`)
keep the existing credit. This is the two-value shape; the single-field
sibling rule (#14814) covers exactly one changed value. Both rules read the
field off the owner's result directly (`f().timeout`) or through a one-hop
local alias of the owner call (`const cfg = f(); cfg.timeout`, #14856): the
alias form is affirmatively not observing, not merely unconfirmed. A
whole-result assertion on the alias and the changed field through the alias
(`cfg.retries`) keep their credit; a foreign or mutated local is not the
owner's result. A compound assertion
subject is not a field projection of the owner's result: in
`expect(f() ?? defaults.config)` the trailing `config` belongs to the
fallback while the assertion receives the whole object `f()` returns, so it
keeps its credit. A plain projection is a base with no top-level operator,
or a call or member-access chain that a small grammar accepts (#14928): a
postfix non-null assertion (`f()!.timeout`), optional chaining, a prefix
negation (`!f().enabled`) and a balanced generic call (`f<string>()`) are all
projections of the owner's result, so an untouched field read through any of
them drops to `weakly_exposed` too (a generic call is not yet resolved as an
owner call, so it already reads `weakly_exposed`). A key-list change, a
shorthand or spread member, a computed key and a literal of fewer than two
fields are outside this multi-value rule.

A constant object is read by key in the same way (#22719). For a changed line
inside a top-level `const codes = { ... }`, also in a type assertion or
`Object.freeze(...)`, the keys that lead to the line are known: `x`, then `A`.
A strong assertion that compares nothing but a read of another key of the same
literal (`codes.x.B`, `codes['y']`) with a literal passes whatever `A` is, so
it is no evidence for the change; so is a call of a plain object method
(`codes.toString()`). A longer expression (`codes.B + limit`) or an expected
value that is no literal (`toBe(codes.A - 500)`) can hold the changed key and
keeps its credit. The other key must be written in the literal and its
value must hold no function, class, `this` or counter (`next++`) and must not
name the constant,
because such a value can answer with the changed one. A read of the changed
key, of an object around it, of the whole constant or through a computed key
keeps its credit. A call of another key's function (`codes.add(1)`) leaves the
change out too when the function, written in the literal or declared once in the
file, reads nothing but its parameters, its own variables and built-in names,
every argument is a plain value, and no spread or computed key can replace the
function (#22714). A constant built by any other call (`make({ ... })`) is not
read by key: the call can tie its keys together.

A key-level edit of a one-line returned literal follows the same reading
(#18007): a key added, removed or renamed, or a spread member added, removed
or changed. A field is untouched when the literal lists it on both lines
with the same value (a shorthand `retries` counts as `retries: retries`)
and the same spread members follow it, in the same order, on both lines
(a field that moves across any spread, even the first of two, may now be
overridden or now override); when a spread member changed, it also sits after
every spread member, so no spread can override it. A strong assertion whose outermost
plain field read off the owner's result names an untouched field
(`f().retries` while `timeout` was added, `mode` removed or renamed, or
`...extra` added before `retries`) reads `weakly_exposed`. A read of an added
or renamed key (`f().timeout`, `f().kind`), a read of a field a changed
spread may override (`retries` before a new `...extra`), a read of a key the
literal does not list (it may come from a spread) and a whole-result
assertion keep the existing credit. A repeated key keeps the existing
credit. Multi-line literals are outside this rule (#17981).

For the two-member form `return { retries: 5, verbose };`, a change between
decimal integer literals on the explicit field cannot change the unchanged
shorthand binding. A direct assertion on `config().verbose` therefore reads
`weakly_exposed`, while `config().retries` keeps its exact-field credit. This
case requires the same two distinct names in the same positions and a bare
zero-argument owner call. An expression that could write to `verbose` while
building the object remains outside this rule.

The sibling rules also read a literal written one field per line (#17981):

```ts
return {
  id: 1,
  name: name,
  role: "member", // changed from "user"
};
```

The changed line is one whole `key: value` field of the owner's own returned
literal; the statement's lines are joined into the one-line spelling, once
with the removed line and once with the new one, and read by the same rule.
`expect(mk("bo").name)` then names an untouched sibling and reads
`weakly_exposed`; `expect(mk("bo").role)`, the alias read
`const r = mk("bo"); expect(r.role)` and a whole-result assertion keep
`exposed`. The forms read are `return {` and `return ({` in the owner's body
or inside its plain control-flow blocks (`if`, `else`, `for`, `while`, `do`,
`try`, `catch`, `finally`, `switch`), and the `=> ({` body of the owner's own
single arrow; `//` comments and sibling values that span lines are allowed.
The existing credit is kept when the literal is not plainly the owner's
result (a nested function's or callback's `return`, a literal bound to a local
first, anything chained after the closing brace such as `} as const`), when
the changed value, old or new, holds a parenthesis, `++`, `--` or an
assignment (a call or a write whose effect a later field can read), when the
changed line sits inside a template literal or a nested value, when a block
comment sits in the statement, and for every member the one-line rule already
leaves alone (shorthand, spread, computed or quoted keys, methods, accessors,
two fields on the changed line).

A read that gives one answer for the old and the new returned literal is
not a witness either (#17980). When the changed line is `return <literal>;`
before and after, closing `;` included so that no later line continues the
expression (an ASCII quoted string without escapes, a finite decimal
number, `true`, `false`, `null`, `undefined`, or a one-line array of those)
and it is the only `return` of a function or arrow owner, written directly
in the owner's body, and that line is the only line the diff changes in the
file (a second changed line, such as an earlier `return` the same edit
removes, can be what the test read), a strong assertion whose subject is exactly one owner
call under `.length`, `[n]`, `.at(n)` or `.includes(<literal>)` is computed
for both literals. So is an `===`, `!==`, `==` or `!=` comparison of one
owner call with such a literal, in either order, also inside parentheses,
`!(..)`, `Boolean(..)`, a one-element array, `Promise.resolve(..)` or a
further comparison with `true` / `false` (#19028): for `return 10;` to
`return 12;`, `expect(ten() === 5).toBe(false)` answers alike and does not
witness, while `expect(ten() === 10).toBe(false)` answers differently and
stays `exposed`. `==` / `!=` are computed only between values of one type.
A local bound to the comparison and a returned expression that is not a
literal keep the existing credit, so those shapes can still read `exposed`.
A `<`, `<=`, `>`, `>=` comparison compared with `true` or
`false` is not a strong assertion at all (rule 9b) and is not read here.
Equal results (`role("bo").length` for `"user"` and `"mate"`,
`tags("x")[0]` for `["a", "b"]` and `["a", "c"]`) mean the assertion reads a
value the change does not move, so it does not confirm the observation and
the finding does not read `exposed`. Different results (`.length` for
`"user"` and `"member"`, `[1]` above) keep the existing credit, also where
rule #18185 would lower the projection by its kind alone: the computed pair
is the stronger reading. So does
everything this rule does not compute: a returned expression that is not a
plain literal, an owner with a second `return`, a `return` inside a block, a
nested function or class, a method, `async` or generator owner, a `finally`,
any other projection (`.toUpperCase()`, `String(...)`, `.slice`), a local
bound to the owner call, and a subject that is not exactly one owner call.

The same computation reads one field of a returned object literal (#21734).
When the owner passes the conditions above and its `return` is the whole
literal (on one line or one field per line), a changed field whose old and new
values are plain literals as above is projected from the subject
`<one owner call>.<field>`: `make().label.length` reads 3 for `'yes'` and for
`'yep'`, so it does not confirm the observation (`weakly_exposed` for a
field change). Any other strong assertion that observes the change, such as
`make().label` or `make()`, still confirms, and so does a projection that
differs. The rule reads nothing when a member is a shorthand, spread, computed
or quoted key, method or accessor, when a key repeats or is `__proto__`, when
the two versions list different keys, when the literal holds a comment or has
anything chained onto it, or when the subject reaches the field through `?.`,
`!`, a cast, brackets or a local. It also reads nothing when a changed field is
not a plain literal on both sides, or when anything outside the literal changed
(`check(); return {..}` to `boom(); return {..}`), since the test can fail on
that. An owner whose source holds any non-ASCII character is not read either.

The rest of the assertion can still notice the change, so it keeps its credit
when the expected side, a message that runs code, or an argument of the
observed call reads the moved field again (`toBe(make().label === 'yep' ? 3 :
4)`), directly or through one local. An owner that names itself is not read,
nor is an index read of `-0` against `0`, which `toBe` tells apart. An
assertion this rule withholds is passed over when the exact check on a
destructured field (`const { label } = make(); expect(label).toBe('yep')`) is
judged as the test's sole assertion.

`toHaveLength(n)` and `toHaveSize(n)` are weak oracles: alone, or beside an
equal projection, they do not report `exposed`, so no projection rule reads
them.

**A read that hides the changed result earns no exact credit (#20317).** Rule
18 reads an owner call that returns the same value before and after the edit.
When the call returns another value but a strong assertion reads it through a
part read, a rounding or a clamp, the whole observed expression is evaluated
on both versions: the old and the new one-line `return` on the call's literal
arguments, then the expression around that result. `Math.round(tax(10))` is
`2` for `amount * 0.2` and for `amount * 0.21`, and
`greet("a b").split(" ")[0]` is `"a"` for `name + "!"` and for `name + "?"`,
so those assertions pass on both versions. The finding reads `weakly_exposed`
when every assertion of every oracle-eligible related test is read this way, a
weaker one beside the exact one included, none evaluates to another value after
the edit, and at least one hides a changed result. Those assertions must also
hold every mention of the owner's name in the workspace, its declaration,
exports and imports aside: a helper or a hook in the test file, `[10].map(f)`,
a thrown check, a caller in another source or a default export keeps the
reading the finding had, because a check behind it may notice the edit. A bare local is read through its single initializer
(`const cents = Math.round(tax(10))`).

The expression may use literals, arithmetic, comparisons, the bitwise
operators, `Math.round` / `floor` / `ceil` / `trunc` / `sign` / `abs` / `min`
/ `max`, `parseInt` in base ten, `toFixed`, `.length`, an index read, a
spread into an array literal, and the string and array part reads `slice`,
`substring`, `charAt`, `at`, `charCodeAt`, `indexOf`, `split`, `join`,
`replace` and `replaceAll` of plain text, `toUpperCase`, `toLowerCase` and
`trim`, over printable ASCII text. Everything else keeps the reading the
finding had: a read that differs (`Math.round(tax(250))`), a regex, an
optional chain, a conditional, another call, a non-literal argument, a read
past the end, a `toFixed` tie, `parseInt` of `0x` text without a radix, an
expected side that names the owner, a test that binds the owner's name, a read
through `Math` or `parseInt` in a test file that declares, assigns, spies on or
hands on that global, and a returned expression that names `String`, `JSON` or
`Math`.

**Rule 25. A read of an unchanged child of a changed field is not witnessed
(#14858).** When a changed field's new value is an object literal of simple
`key: value` members whose values are plain literals (a number, a string,
`true`, `false`, `null`, `undefined`) and none of which is `__proto__`, the
children the change moves are those whose value differs from the old literal's
same key, plus any key the change drops. A member with an effect
(`n: (counter = 5)`) or a prototype entry keeps the existing credit, since it can
move a child whose text is unchanged. When
the old value is a number or boolean literal, every new child is moved, and so
is every member the old primitive answered through its prototype (`toFixed`,
`valueOf`); any other old value (a string, an array, `null`, an expression)
keeps the existing credit, since its members (`.length`) or behavior (a throw)
are not modeled. A strong assertion whose path is
`<owner call>.<changed field>.<child>`, with the changed field read directly off
the owner's result, and names a child the
change does not move (`f().retries.other` while `retries: 3` becomes
`retries: { n: 5 }`) observes a value the change never alters: the finding
drops to `weakly_exposed`, not `exposed`. A read of a moved child
(`f().retries.n`), the whole field and a changed value
that is not an object literal keep the existing credit. The alias
form of the sibling rule (`const cfg = f(); expect(cfg.verbose)`, #14856) reads
`weakly_exposed` and its changed-field control (`cfg.retries`) stays `exposed`.

**Rule 31. An awaited `waitFor` supplies its callback's assertions
(#21732).** Testing Library's `waitFor(callback)` and Vitest's
`vi.waitFor(callback)` call the callback again until it stops throwing, await
a promise it returns, and reject when it never passes. A test that awaits or
returns one therefore fails unless every unconditional assertion of the
callback held in one attempt. Those a passing attempt settles are collected as
the test's own, and every other rule reads them as if they stood in the test
body. The test must establish the reading:

- `waitFor` is a named import (under any local name) from
  `@testing-library/dom`, `react`, `react/pure`, `react-native`, `preact`,
  `vue`, `svelte`, `angular` or `@solidjs/testing-library`, or a member of the
  `vi` (or `vitest`) export of `vitest`. A `waitFor` from a project module,
  from `@testing-library/react-hooks` (which reads the callback's return
  value), an ambient `vi`, and a name the file, suite or test re-declares
  promise no such contract and are not read. A project's own re-export of
  Testing Library is one of them: following it is not part of this rule.
- The call is the operand of `await`, or is returned to the runner. A floating
  or `void` call, one kept in a variable, and one with a chained `.catch` are
  not read. A `try` with a swallowing handler withholds it as it withholds
  any awaited assertion.
- The callback is an inline arrow or function without parameters that is not
  a generator. Only its leading expression statements, declarations and
  `return` argument are read: a branch, loop, `try` or block ends the walk,
  because it can skip an assertion or return before one.

A passing attempt says less than one check after the code has settled: a
check that something has not happened, or of how many calls there are so far
or which is the last, can pass on the first attempt and fail later. A
negated check (`.not`, `notStrictEqual`, `t.not`) and the call-count,
last-call and last-return matchers inside the callback are therefore not
collected. A value the test already holds (`result.current.status`, a queried
element) can pass through the expected one before it settles on another, so
only two observations are: a mock's recorded calls, which stay recorded, and a
fresh call of a function the file imports, `owner(args)`, with an optional
`await` and member path. An imported getter of changing state
(`expect(getTotal())`) is read as such a call; its passing attempt can be an
intermediate one, as with the direct spelling. The reader that finds a changed
callback argument unread, or the same on both versions for the test's input,
reads the callback's statements in place of the `waitFor`: `run(2, send)` with
`await waitFor(() => expect(send).toHaveBeenCalledWith(4))` is no witness of
`send(q * 2)` becoming `send(q + 2)`. (Before this limit was set, an
exact check of `result.current.data` credited an unrelated changed call in
refinedev/refine `useLogout` and `useForgotPassword`, through the effect
reading #20694 tracks.)

**A line no exact test reaches earns no exact credit (#21282).** It is asked
after every rule that reads a shape of its own. `menu.add(false)` returns at
`if (typeof item !== "object")`, before the added `this.label(item);`, so an
exact assertion in that test, on whatever value, passes with and without the
line. The finding reads `weakly_exposed` when all of these hold:

- the changed line lies in an arm, or below an early exit, that the reader of
  #17978 and #8569 can state as a condition. When another changed line
  stands above it, only the exits above that one count;
- every oracle-eligible related test that carries an exact assertion shows each
  of its owner calls, on any receiver, with literal arguments that keep the
  line from running. A constructor is called as `new Cart(..)` (#23166). A test
  without an exact assertion earns no such credit and is not asked, unless it calls the owner on an object that the tests share, which
  a later one may read: made outside the tests (`const menu = new Menu()`) or in
  `beforeAll`. An object that `beforeEach` makes anew is not shared;
- its file names the owner only in calls inside tests, no string of the file
  spells the owner's name (`vi.spyOn(menu, "add")`) other than the title of a
  test or suite (`describe("add", ..)`, #23519), no pattern takes it from an
  object (`const { add: put } = menu`), and the file loads no
  module by a call (`require(..)`, `jest.requireActual(..)`, `import(..)`);
- no other code names the owner, since that code may call it with other
  arguments. A test file that exports something, or holds no test, counts as
  such code (`test/helpers/put.ts`); another suite of tests does not. A string
  that is the owner's name counts as well (a call through `menu["add"]`,
  `const key = "add"`);
- every source file of the workspace was read, with none excluded by the
  configuration.

The rule only withdraws credit. A test that makes one call past the exit keeps
it. A name put together from parts (`"a" + "dd"`) is not seen. Nor is an earlier test on another object, when the line
writes a variable of its module that a later test reads.
Owner: `typescript/classifier/never_reached.rs`. The production-path
positive and controls are
`a_line_no_exact_test_reaches_earns_no_exact_credit`,
`a_line_an_exact_test_may_reach_keeps_its_credit` and
`a_guard_that_no_new_expression_enters_earns_no_exact_credit` in
`crates/ripr/tests/typescript_line_never_reached.rs`, with the fixtures
`typescript_exact_test_never_reaches_line` and
`typescript_exact_test_reaches_line_control`.

**Rule 8. A mocked dependency on the changed line is `static_unknown`.**
When the changed line calls a symbol imported (`imported_symbol_call`)
from a module that the owner file imports (`TypeScriptOwner.imports`),
and every test file holding an assertion that credits `exposed` mocks that
module, a ladder result of `exposed` reads `static_unknown` instead. A
module mock applies to its whole test file and to no other, so it is read
per file: when one crediting assertion sits in a file with no such mock,
`exposed` stands, with the limit as advisory below. ripr reads mock
calls written in the test file and in the runner setup files that govern it
(#15949, see Reach); `automock` and automatic `__mocks__` are not modelled.
The result then is: reach Yes, observe and
discriminate Unknown, `static_limit_kind: mocked_module`,
`gap_state: static_limitation` and `typescript_mock_only_observer`. The
mock specifier resolves from the test file and the import source from the
owner file; both must name the same module, and the same callee's module
must be mocked in every such file (files that mock different callees each
run the other callee for real, so `exposed` stands). An unresolved mock
specifier counts as a match, and so does an unresolved non-relative
specifier whose last segment names the resolved module's file or
directory (fail closed: its identity is unknown, and the cost is an
abstention, not a credit). Other ladder results are unchanged.

Otherwise a static limit is advisory and never moves the class. An
`exposed` finding then keeps `static_limit_kind`, the limit's `missing`
text and `gap_state: static_limitation`, but does not carry
`typescript_mock_only_observer`, whose text says the observed behavior is
opaque, which the class contradicts.

### Decisions

The owner delegated these choices on 2026-10-04 ("make reasonable documented
decisions and proceed"). Each records the adopted option, why, and the
rejected alternative. Any can be reversed later without touching the rest.

1. **Snapshot strength.** Adopted: `snapshot` / medium, as the code reads,
   matching the Rust chain (RIPR-SPEC-0231 step 6). The class never reaches
   `exposed` from a snapshot, which is what RIPR-SPEC-0027's "weak /
   static-limited" protects. RIPR-SPEC-0027 is amended. Rejected: weak,
   which would split TypeScript from Rust for no class difference.
   Amended by RIPR-SPEC-0247 rule 3: an inline snapshot with literal text
   reads `snapshot` / strong. Amended by RIPR-SPEC-0258: so does a
   `toMatchSnapshot()` whose committed entry the test file names.
2. **Value-family guard.** Adopted: the code's guard on ReturnValue and
   FieldConstruction, because it is the fail-closed reading and existing
   tests pin it (`ts_returnvalue_unrelated_strong_assertion_downgrades`).
   RIPR-SPEC-0098 is amended. Rejected: drop the value guard to match
   RIPR-SPEC-0098's text, which would restore false `exposed` on unrelated
   assertions.
3. **Alias rename (D2).** Adopted: rule 7, alias arm only, because
   RIPR-SPEC-0102 is accepted and states the class stays `exposed`. A
   default-import local got no credit here, because RIPR-SPEC-0102 puts
   default imports out of scope; RIPR-SPEC-0251 now adds it. Rejected: amend
   RIPR-SPEC-0102 to `weakly_exposed`, which would keep a false downgrade
   of the most direct discriminator.
4. **Substring owner match (D3).** Adopted: rule 6 in the value branch
   only. Rejected: whole identifiers in the effect side-channel rule too,
   because there a substring miss grants credit, so tightening it would
   add credit.
5. **Static limits (D4).** Adopted: rule 8, fail closed, read per test
   file so an unmocked crediting file keeps `exposed` (example 33). A mock of a
   module whose symbol the changed line calls can swallow the changed
   value (the measured `fee` counterexample reads `exposed` today), so
   static evidence cannot say the assertion observes the change. The
   owner's imports and the changed-line call are already extracted
   (`TypeScriptOwner.imports`, `imported_symbol_call`). Rejected: keep
   `exposed` under every limit, which the counterexample shows is false
   exposure. Rejected: cap the class under any limit, which would also
   demote exposures where the mocked module is not on the changed line
   (example 24) and where an unmocked imported call runs real code
   (`missing_import_graph` alone).
6. **`toThrow(Error)` (D5).** Adopted: rule 4. RIPR-SPEC-0097 is amended.
   Rejected: drop class payloads entirely, because a specific class does
   pin the thrown type. Rule 4 also closes the class-only payload on a
   message-only change, which passes on both versions, so
   `toThrow(TypeError)` no longer credits one. Rejected: keep it strong,
   which credits that payload. Also rejected: require the class to be a
   changed token, which would demote class payloads on every change that
   is not message-only, such as the condition change in RIPR-SPEC-0097's
   fixture, beyond the over-credit measured here.
7. **Jest `.not`.** Adopted: rule 2, mirroring chai `.not` and AVA `t.not`.
   Rejected: keep `.not` unrecognised, which mislabels `expect` as a
   helper.
8. **`expect` identity.** Adopted: rule 3. Rejected: require an explicit
   runner import, because Jest and Vitest globals are the common form.
9. **`await test(...)` (D8).** Adopted: rule 1, because the false
   `no_static_path` claims no test exists. Rejected: disclose
   `typescript_test_extraction_partial` only, which keeps a real test
   invisible.
10. **Receiver gate.** Adopted: keep "any first parameter". Rejected: a
    runner-import gate, because the fixture
    `fixtures/typescript_tape_equal_oracle` registers tape tests without an
    import and there is no measured over-credit beyond the `done` case.
11. **Mock strength.** Adopted: `mock_expectation` / medium, so a mock
    matcher never yields `exposed`, matching RIPR-SPEC-0231 step 9.
    Rejected: strong for `toHaveBeenCalledWith` with literals, which no
    spec promises. Amended by RIPR-SPEC-0247 rule 1: an all-literal
    payload on a test-local mock the owner calls once through a parameter
    reads `mock_expectation` / strong.
12. **chai and `node:assert` message checks (#6686).** Adopted: rule 10,
    because the corpus mutants show the first draft's `broad_error`
    reading was a false actionable verdict for a literal message check,
    the same evidence the Jest table already credits. Rejected: keep them
    weak, which leaves those cases scored false actionable (#6654).
    Rejected: credit any `throws` argument, because a bare or unanchored
    regex can admit both messages.
13. **Message-only payload reading (#6798).** Adopted: a payload credits
    when it matches exactly one of the old and new messages. Rejected:
    "excludes the old message", the first draft, because the corpus
    scores tests that pin the old message and fail on the new one
    (`jest-spec0234-ex12`, `mocha-spec14-chai-throw-string`) and those
    discriminate the change, while a payload that matches neither
    message fails on both versions whenever the throw runs and so
    separates nothing.
14. **Literal tables (#6798).** Adopted: rule 11, because a literal row
    is the same evidence as a hand-written test with those literals.
    Rejected: resolve tables held in a `const`, which needs scope
    resolution the adapter does not have. Amended by #9533: a top-level
    test-local `const` table that the test names only in its declaration
    and in one `for...of` loop is resolvable without scope analysis, so
    that one loop shape reads per row (rule 11).
15. **Default-exported object members (2026-10-19).** Adopted: rule 5's
    default-object arm, for the axios `utils.merge` shape that read
    `no_static_path` (`jest-mined-default-export-object`). A plain
    `{ name }` object cannot change which function `name` holds, so a call
    through it is a direct call. Rejected: crediting a member of any object
    literal or of a CommonJS `module.exports = { ... }` object (a spread or
    later write can replace the member), and following a renamed entry
    (`{ merge: mergeImpl }`), which needs the owner name to differ from the
    exported name.
16. **Function-reference callbacks (2026-10-20).** Adopted: rule 12, for
    the jest `function sumsEveryValue() {...}; test("...", sumsEveryValue)`
    shape that read `no_static_path` (`jest-mined-test-fn-reference`). A
    function declared once and mentioned only as a test callback cannot be
    replaced between declaration and registration. Rejected: resolving
    `const` arrow bindings and parameterised factories
    (`jest-mined-suite-factory`), which need call-site parameter binding.
17. **Suite-factory calls (2026-10-20).** Adopted: rule 13, for the jest
    shared-suite helper that read `no_static_path`
    (`jest-mined-suite-factory`). Expanding the call and rerunning the
    unchanged extractor keeps every existing gate (shadowing, relation,
    admission) in force, where a parameter-binding model in the extractor
    would duplicate them. Rejected: factories reached through a wrapper,
    export or alias, argument expressions (`sumAll.bind(null)`, arrows,
    members), and parameters used as values or in templates; each needs
    data flow the adapter does not have.
18. **Field updates a test reads (2026-10-22, #9515).** Adopted: a changed
    `this.f += e` / `this.f = this.f + e` in a class method is a
    return-value change when the method has one write to `this.f`, the
    statement sits at the top level of the method body, and a strong,
    pinned, exact-value assertion whose observed expression is exactly
    `recv.f` reads it from a `const`/`let recv = new Class(..)` the test
    called the method on, in the read's own scope, as a statement of its
    own, before the read. The method body has no `return` or `throw` before
    the statement, no nested function or arrow, and uses `this` only as
    `this.name`; the old line updated the same field. The receiver is only
    ever used as `recv.name` (no computed access, alias, or pass to another
    function) and is not reassigned, written through, or mutated by another
    method call; the owner
    call's argument is not a neutral literal (`0`, `""`, `false`, `null`);
    and the expected value is not one (a zero equals the field's initial
    state). Rejected: early exits, computed or escaped writes, other
    mutators, neutral arguments or expectations, derived observed
    expressions, calls in a braceless conditional or a loop that may not run,
    reads before the call, calls inside a branch or callback, rebound or
    factory-made receivers, `do { } while` bodies, and tables or helpers as
    the expected side (`ts-grid-delete-table`, `ts-grid-delete-helper` stay
    gaps until the adapter resolves literal tables and same-file helper
    assertions, #9534). A getter-backed field is refused by decision 20.

19. **Literal tables and same-file assertion helpers (2026-10-22, #9534).**
    Adopted, extending decision 18. (a) A table-driven expected side counts when
    it is a bare name destructured by `for (const [a, b] of rows)` from a
    constant numeric table (`const rows = [[0, 0], [1, 1]]`, equal-width rows,
    each cell an integer), the owner call is in that loop (and counting loops
    `for (let i = 0; i < n; i++)` bounded by a column or a positive literal),
    nothing rebinds the destructured names, and some row calls the owner at
    least once and expects a nonzero value. Other loops, computed or ragged
    tables, and bounds the scan cannot read refuse. (b) A same-file top-level
    function whose body is exactly one assertion call is treated as that
    assertion at each call site: the call must be its own statement ending in
    `;`, every argument a bare name or non-negative integer, every use of a
    parameter a plain argument or member base, and every mention of the helper
    such a call; a helper free name bound more than once in the
    file (declared, imported, destructured or a parameter) refuses. The
    renamed assertion then passes every ordinary gate (binding, oracle kind,
    pinned expected side, field-update rules). Rejected: helpers with more than
    one statement, defaults, async or generator helpers, aliases and exports,
    computed arguments, strings, and calls inside expressions. Rule 19 reads
    the multi-statement, string and negative-argument shapes this list rejects,
    as a literal-argument rewrite of helpers this pass leaves untouched.
19a. **Values bound outside the test (2026-12-25, #20704).** Adopted: a
    `const` that a `describe` body or the file binds to a one-line call naming
    an import is copied to the start of each test that reads it, on the line
    that opens the test, before extraction. When the first statement of the
    test is a declaration holding the only read, the call replaces the read.
    The copy is then judged like a value the test computes itself. The source
    stays as it is, and the test stays unlinked, when anything but that test
    could change the value: a read outside a test (a hook, a helper, another
    declaration), a write, an unknown method call or an escape in another
    test, or a second binding of the name in the scope. The same holds when
    the call reads a name the test binds or the file reassigns, `this`,
    `arguments`, `await` or `yield`, installs a spy, or spans lines. A value
    the call can fill (a mock, an array a callback pushes to, a store) may be
    reset by the runner or a hook before the test, so no copy is made for a
    test that reads one, nor when a hook, a helper or a write elsewhere
    touches one. What Testing Library's `render` returns is never copied,
    because the library unmounts it after each test. A
    `<Local />` element in the test counts as a call of the default or named
    import `Local`, as in the relation rules.
20. **Failures a handler rethrows (2026-10-22, #9685).** Adopted. (a) A
    `try` whose handler is exactly `catch (e) { throw e; }` (one statement,
    throwing the very binding it caught, no `finally` that can replace the
    completion) passes the body's failure through, so the body's assertions
    count as if the `try` were absent. A bare `catch`, an empty handler, a
    different thrown value, any other statement in the handler, a destructured
    catch binding, or a `finally` that returns or throws still withholds them
    (#8242, #8508). (b) A same-file top-level `function w(fn) { try { fn(); }
    catch (e) { throw e; } }` (synchronous, one plain parameter, nothing else
    in the body) is transparent: a call that is its own statement,
    `w(() => <expression>);` on one line, reads as `<expression>;`, and every
    mention of `w` must be such a call. A wrapper that swallows, wraps,
    logs, awaits or adds a statement keeps its calls unread. Rejected:
    crediting any handler on the strength of its name, and following wrappers
    across files.

20. **Accessor-backed fields (2026-10-22, #9768).** Adopted, extending decision
    18. A field update is not credited when the owner's class, in the same
    file, declares `get <field>` or `set <field>`: reading the field runs the
    accessor, which need not return what the changed statement wrote, so an
    exact assertion on it does not observe the update. Rejected: modelling the
    accessor body (it can compute anything), and `accessor <field>` auto-
    accessors, which the owner index does not record yet.

Known limits of the textual write scan (#9182): the literal/comment masker
reads `</div>` in `.tsx` text and a backtick inside a regex literal wrongly, so
a write hidden by either is not seen; a postfix `++`/`--` before `/` is
division, not a regex. These are fail-open only for files that already defeat
the masker.
21. **CommonJS function exports (#9181).** Adopted: rule 19, because
    minimist exports one function and reads `no_static_path` while its
    own suite fails every mutant of the line, and the ESM twin already relates. The gate is a bounded refusal
    corpus, not a proof that the export is known: it refuses the module-object
    routes it can name, and the claim is limited to shapes where the exported
    value is the declared function.
    Rejected: crediting `require()` of an ES module's default export
    (runtime namespace object) and an arbitrary `module.exports = expr`.
22. **Mock call counts (2026-10-22, #9684).**
    Adopted: for a changed side-effect call (a probe whose
    change is to what the owner's call sends), an assertion whose observed
    expression ends in `.mock.callCount()` or `.mock.calls.length`, or in the
    bounded Sinon/Jasmine spy forms `.callCount`, `.callCount()`,
    `.getCalls().length`, `.args.length` and `.calls.count()` (#13766; any receiver; no `.mock` segment exists to bind, so
    the rule fails closed; `.args.length` needs a receiver that is not a
    one-call record such as `firstCall`, `lastCall` or `getCall(n)`, whose
    `args.length` is that call's arity),
    including optional chains, literal computed keys, and unambiguously bound
    callback-local `const` aliases of those paths, counts calls and reads
    `mock_expectation` / weak (#10174),
    like `toHaveBeenCalledTimes`, under any matcher (the classifier applies
    this; extraction still labels the equality `exact_value`). Rejected:
    crediting the count as an exact value of the arguments the changed call
    sends. Not demoted: a deleted call, an added call (a changed line with
    no removed counterpart, which a count sees), or a value that decides
    how many calls run (a count sees both), and `mock.calls[0].arguments`
    pins, which keep their reading. Alias resolution follows straight-line
    callback-local constant identities, including supported named callbacks,
    and refuses names bound more than once anywhere in the registration.
    An admitted nested callback keeps its own constant identities. Standalone
    unconditional lexical blocks retain their own scope, including nested blocks.
    A name also read outside its declaring callback or block is unresolved
    rather than capturing an unrelated outer value; alias facts admit no new assertions.
    A count binding cannot supply exact argument evidence even when declared
    lexically later; this demotion establishes no execution or admission. Count facts are read once per related test; ordinary argument
    pins do not trigger repeated whole-test parsing. Mutable, destructured,
    outer-scope and ambiguous aliases, dynamic keys within the count
    suffix, arithmetic on a count, and other count APIs (for example Sinon
    `calledOnce`) retain their existing reading; they are
    not covered by this bounded recognizer. A Sinon-named receiver that is
    merely a plain counter with a `callCount` member also loses argument credit,
    a deliberate miss rather than wrong credit. Ambiguous alias spellings and a
    test body that fails to parse retain the existing reading (a disclosed
    fail-open). When the parse worker refuses, a textual fallback demotes only
    plain identifier-path receivers of the same count suffixes (no optional
    chain, index or alias), so a worker failure cannot restore exact credit for
    those. `toHaveBeenCalledTimes` already reads weak mock
    evidence without an exact-value equality.
    For the separately bounded #12949 case, a direct test imports unaliased
    `test` and `expect` from the same `vitest` or `@jest/globals` module and
    passes a fresh empty array and an ASCII string literal to a single-statement
    owner whose `array.push(value)` argument changes to `value.toUpperCase()`. A length
    pin does not observe the appended value. The recognizer admits only the
    exact straight-line shape, standard bindings and inert literal assertions;
    it withholds count and unrelated assertions from both oracle ranking and
    sink observation. An exact pin on index zero that distinguishes the
    literal from its uppercase form retains credit. The Jest extension requires
    a plain `test(...)` or `test.only(...)` registration on that imported binding;
    `test.only` also admits a third, finite nonnegative numeric literal timeout
    up to 2147483647. Computed timeouts and extra arguments retain their prior
    readings. An unused import cannot authenticate another registration, and a locally
    replaced `only` member is refused. Existing Vitest registration readings remain unchanged.
    Mixed-framework pairs, global Jest bindings, renamed imports, added or multiple push arguments,
    aliases, mutation, shadowing and unrecognized forms retain their prior
    readings. This syntax-first preview assumes ordinary native
    Array and String behavior; it cannot inspect every external setup module.
    Input and expected string literals are compared as parser-decoded values;
    different escape spellings cannot supply or suppress value credit merely
    because their source text happens to match.
    Empty `[]` array-type brackets do not count as computed member writes;
    nonempty computed writes remain replacement refusals. The factory-getter
    consumer has a separate reach and replacement control for that distinction.
23. **Factory-built getter receivers (2026-10-30, #10402).** Adopted: a getter
    owner is related to a test that binds `const box = factory(...)` once and
    asserts `expect(box.<getter>)`, when the owner's module exports `factory`
    and every `return` the factory runs is `new Class(...)` of the getter's own
    class (not async or a generator, ending in a return or throw, never naming
    the class except as `new Class`, and the only declaration of its name,
    never reassigned). The test reaches the factory through a resolved named,
    renamed or default import, or a resolved namespace import; a same-file
    callee is not followed. The class and every same-file ancestor must be
    unable to replace the getter on an instance: no instance field of that
    name, `this.<getter> =`, constructor that returns a value, repeated or
    reassigned class name (cast and non-null targets included), or second
    getter of the name; an ancestor that is imported or not a plain
    identifier refuses. The owner file is scanned with a closed rule: ANY
    mention of `defineProperty`, `defineProperties`, `setPrototypeOf`,
    `replaceProperty`, `__proto__` or `Class.prototype` refuses, whatever the
    arguments or spacing. The relation is refused when
    the receiver is declared twice, written again, bound by a catch, function,
    arrow or loop parameter, or mentioned outside the block that declares it;
    when the factory call is not the whole initializer; when the read is not
    the subject of an `expect(...)`; when the test file mentions `defineProperty`,
    `defineProperties`, `setPrototypeOf`, `replaceProperty`, `__proto__`,
    `replaceGetter`, `replaceSetter`, `proxyquire`, `rewire` or
    `createStubInstance` at all (or `td.replace` / `testdouble.replace`),
    contains a `spyOn` that is not a call with a plain string-literal member
    name, a `mocked` of anything but an identifier path, an index assignment,
    or an argument list past the scan bound (the closed rule refuses every
    name); when the arguments of any `spyOn`, `mock`, `doMock`, `stubGlobal`,
    `stub`, `replace`, `mockImplementation` or `mockReturnValue` call, or a
    `.name =` assignment target, name the getter, the class or the factory,
    whatever its fabrication form; when the owner module is mocked;
    and for computed access. The relation reads like a constructed receiver
    (`receiver_owner_call`), so it lends reach and the assertion's oracle, and
    the classifier then decides the class exactly as it does for
    `new Class(...)`: the factory adds no strength of its own, and a changed
    line the oracle discriminates can read `exposed` as it would with a
    constructed receiver. Rejected: following a factory that returns a
    subclass or a union, crediting a receiver declared outside the test body,
    and crediting a call of the factory without a getter read. Known limit: an
    `expect(...)` on a different object elsewhere in the same test can still
    donate its oracle, as for a constructed receiver. A class or accessor
    decorator refuses; a decorator on another declaration is not examined. Helper or setup
    modules (an imported local helper, jest `setupFilesAfterEnv`, vitest
    `setupFiles`, an owner-module `patch()` export) that patch the prototype
    are not scanned, as for a constructed receiver; obfuscated spellings
    (`Object["define" + "Property"]`) and a mid-line shadow of the factory
    name are not detected. Also not detected, with the same parity for
    constructed receivers: a module patched through `Object.assign` or
    `Reflect.set` on a CommonJS namespace, a prototype getter removed with
    `delete` or `Reflect.deleteProperty` (including an owner-side
    `delete (Cached as any).prototype.value`), and rebinds spelled through
    `eval`.
    Default and whole exports (2026-12-25, #20493): the factory may also be an
    anonymous default export (`export default v => new Class(v)` or `export
    default function (v) {...}`), or a CommonJS module's one whole export
    (`module.exports = factory;`, `module.exports = v => new Class(v)`, or
    TypeScript `export = factory;`). The whole export passes the file-level
    `module.exports` gates of rule 19, sits in a file with no ES export
    statement and no `__esModule` mention. A factory named by a whole export
    must also have the only declaration or write of that name anywhere in the
    file: one declaration spelling and no other write, on both source masks,
    because a block-level `function factory` rebinds it in a sloppy script
    (Annex B.3.3). A function expression named like the class it builds is no
    factory, since its own name shadows the class. A test destructure such as
    `const { factory } = require(...)` shadows a default, aliased or namespace
    import of the same local. It is reached by a default import
    or by a whole-module `require` local that the test file never writes,
    binds to nothing else and does not shadow. A named `require` destructure,
    `module.exports = { factory }` and a default export re-exported through
    another module are not followed. A method called directly on the factory
    call (`factory(x).method()`) is not covered by this rule.
    A leading pass-through also qualifies (2026-12-25, #20623): a top-level
    `if (p instanceof Class) return p;`, braced or not and with no `else`,
    ahead of the `new Class(...)` returns, where `p` is a plain parameter with
    no default value that the function never assigns. Both paths then yield an
    instance of the class. The class name may also appear inside a parameter's
    type annotation (`input: number | Colord`), which is erased; a parameter,
    destructured name or default value spelled like the class still refuses. A
    negated or compound guard, a guard on anything but a parameter, a guard
    that names another class or returns another value, and a guard body with
    anything beside the `return` refuse as before. The value passed through
    may be an instance of a subclass that overrides the member, so a factory
    with a guard refuses when its file writes `extends Class` anywhere, or
    mentions `hasInstance`. Known limit: a subclass declared in another file
    (the test file included) and passed to the factory is not detected.
    A bodiless class method (a TypeScript overload signature, an `abstract`
    method, or a `declare class` member) defines nothing at runtime and is
    not an owner (#18442). The overloaded implementation is then the only
    member of its name, so the second-getter-or-method-of-the-name refusal
    above no longer fires on overloads (of two bodied members of one name,
    rule 26 marks the earlier overwritten and only the live one gets the
    factory), and a factory-built receiver (`const r =
    okAsync(1); r.andThen(...)`) relates the implementation. A diff that
    touches only a signature line maps to no method owner.

24. **NestJS testing-module receivers (2026-12-09, #18085).** Adopted: a
    test-scope receiver that a `beforeEach`/`beforeAll` hook writes as
    `name = <module>.get(X)` or `name = await <module>.resolve(X)` (type
    arguments allowed, exactly one argument) is a receiver of `X`, like
    `name = new X()`, when the file imports from `@nestjs/testing`, the same
    hook declares `const <module> = await Test.createTestingModule({...}).compile()`
    (for other calls between the two see the wider forms below), and `X` is a bare entry of
    that module's own `providers` or `controllers` array. A spread entry
    refuses the module, and a `{ provide: X, ... }` entry refuses `X`, because
    `useValue`, `useClass` and `useFactory` hand back another object. The
    receiver then passes the ordinary scope-receiver rebinding and replacement
    checks. Body form (2026-12-16): a test callback whose own top-level
    statements declare the module the same way and then `const name =
    <module>.get(X)` (or `await <module>.resolve(X)`) makes `name` a receiver
    of `X` under the same rules, when the body writes `name` exactly once (its
    declaration); a reassignment or a nested redeclaration of `name` refuses
    it. Extraction records those names on the test (file-fact schema 21), so
    the relation readers do not reparse the body. A callback passed by
    reference is not read.
    Wider forms (#22401): the module may sit in a `let` or an outer name when
    the hook writes that name exactly once, before the read. Between the two
    calls `useMocker` and `setLogger` are read through, since they never touch
    a listed class, and `override<Kind>(T).useValue/useClass/useFactory(..)`
    refuses only `T`. A `provide` token may be a name, a string, a member or a
    `get<Name>Token(..)` call. Any other chained call or token refuses the
    module. A test body may declare the receiver with `let`.
    Angular: in a file that imports from `@angular/core/testing`,
    `TestBed.inject(X)` (or `TestBed.get(X)`) and the `componentInstance` of
    `TestBed.createComponent(X)`, read directly or through a fixture name
    written once in the same callback, are receivers of `X` in the same hook
    and body positions. Because the `TestBed` setup may stand in any hook, the
    whole file is read once and `inject(X)` is refused when `X` is a `provide`
    token, is handed to a call that may make it one (`overrideProvider(X, ..)`,
    `MockProviders(Repo, X)`), or has another name (`const TOKEN = X`, which
    refuses `<module>.get(X)` too). It is also refused when the file does not
    show what it provides: a `configureTestingModule` argument or provider
    list that is not written out; an entry that is neither a class, an object
    with its `provide` key, nor a call of a function imported from an Angular,
    NgRx, ngneat, ngx-translate or ng-mocks package; an `overrideProvider`
    token that is not an imported name; or a `provide` token whose name
    the file binds without showing its value (a loop variable, a parameter, a
    name taken out of a pattern, `declare const`, an enum, `list[0]`) or that
    is neither a name, a string, a member, a choice of these,
    `forwardRef(() => X)` nor a `get<Name>Token(..)` call. A bare name counts as a class unless
    it has no small letter, starts or ends with `Mock`, `Stub`, `Fake` or
    `Spy`, ends with `Mocks`, `Stubs`, `Spies`, `Provider`, `Providers` or
    `Testing`, or is a name
    the file itself binds to anything but a class. A file that calls ng-mocks'
    `MockBuilder`, under any name, or hands `TestBed` to a call
    (`jest.spyOn(TestBed, 'createComponent')`) relates nothing through
    `TestBed`. Not seen: a class that
    reaches a helper inside an object (`mockAll({ services: [X] })`); a
    replacement made by an imported module, by a function of another file that
    the setup calls, or by a global setup file; and a hook-built fixture or
    injector that the test body reads (`fixture.componentInstance.save()`),
    which stays unrelated.
    A function of the test file that builds the class (#22417):
    `const users = makeUsers()`, `const { users } = setup()` and `await setup()`
    relate the methods of `Users` like `new Users(..)`, in a test, a hook or a
    suite. The function is a top-level one whose name the file binds once; its
    only `return` is its last statement and gives `new Users(..)`, a `const`
    built that way, or an object literal with one under a plain key. A second
    `return`, a parameter handed back, a cast literal, a call around the
    instance, any use of that `const` in the function beyond reading a member
    (`users.x`, `users.x(..)`) and returning it, a later spread, a pattern default, an unawaited `async` function
    and any replacement of the method in the file refuse it. Not read: a member
    of the object (`setup().users.save()`, `ctx.users.save()`), a call on the
    result (`makeUsers().save()`), and a helper of another file.

### Push into the returned array (#20484)

A changed `<name>.push(..)` or `<name>.unshift(..)` statement is a call
effect, so the effect-family observation guard reads an assertion on the
owner's return value as observing something else. When `<name>` is the array
the owner returns, that assertion does observe it. The adapter does not infer
this from the shape alone: it evaluates the old and the new owner body on the
literal arguments of the asserted call, and confirms the observation only when
the assertion's literal expected value equals exactly one of the two results.

Required, all together:

- the owner is a free function or a `const` arrow with plain identifier
  parameters (no default, rest or destructuring), not `async` and not a
  generator;
- the diff replaces one line, the changed statement is a `push` / `unshift`
  on a top-level `const` array literal, and the body's last statement returns
  that name;
- the edit is an edit of code: the old side is the diff's removed line byte
  for byte (only a trailing carriage return is dropped), the module parses
  with either line, on neither side does the line start or end inside a
  string, template literal, regular expression, JSX text or comment, and both
  owner bodies hold the same statement kinds on the same lines apart from
  those that start on the changed line;
- the whole owner body, run or not, holds only `const` / `let` declarations,
  expression statements, `if`, blocks, `for...of`, `continue`, `break` and
  `return`: no `var`, function or class (declared or expression), label,
  assignment, update, destructuring, `arguments` or `eval`, and no name that
  shadows or repeats a visible binding or the owner's name;
- the owner module binds the owner's name once, at top level, as the changed
  function declaration or `const` arrow, and never writes it (including as a
  destructuring-assignment target), and never references `exports` or
  `module`;
- a strong `toEqual`, `toStrictEqual`, `deepStrictEqual` or (for a primitive
  result) `toBe` assertion reads a call of the owner imported from its module,
  directly or through a local the test body names only in its declaration and
  that assertion;
- the assertion is a direct statement of its `test` / `it` callback body, with
  no earlier statement there that can `return` or `throw`, and that callback
  takes no parameter (a test context can skip the test);
- every argument and the expected value are literals (ASCII strings, numbers,
  booleans, `null`, arrays of these);
- both bodies evaluate completely in the bounded evaluator, which reads
  literals, locals, boolean conditions, `push` / `unshift`, the owner's own
  recursive call and a short list of string and array methods, within step,
  depth, length and stored-item and stored-byte budgets. Copying the result
  out of the evaluator is charged once per reference to a shared array.

Anything else grants nothing: a free name, another call, a thrown or
`undefined` value, a spent budget, a `.not` / `.resolves` / `.rejects` chain or
a test file that replaces a modeled method. A test file grants nothing when
its code:

- names `skip`, `extend` or `arguments` as an identifier, property or literal
  computed key, or indexes `this`;
- uses `expect` other than as a call or `expect.<helper>` (`any`, `anything`,
  `arrayContaining`, `objectContaining`, `stringContaining`, `stringMatching`,
  `closeTo`, `assertions`, `hasAssertions`, `soft`, `not`), or imports it under
  another name;
- binds `test`, `it`, `describe`, `expect`, `assert` or `deepStrictEqual`
  itself, other than by `import` or `require`;
- registers a `before*` / `after*` / `aroundEach` hook with anything but inline
  callbacks that take no parameter and numbers, or names a hook other than by
  calling it;
- uses `process` other than as `process.<member>` with a member that is not
  `exit`, `abort`, `reallyExit` or `kill`, or imports from `process`;
- imports a relative module only for its effects (`import "./setup"`).

Nor does a test file whose text names `addEqualityTesters` or
`addSnapshotSerializer`, or a test file or owner module whose text (comments
and strings included) names `prototype`, `__proto__`, `eval` or `Function(`.
A changed push that no asserted input reaches, a length-only or partial
assertion and an edit that leaves the returned value alone therefore keep
their earlier reading. The rule reads only this effect; it does not change the
recursive-owner boundary guard. Not read: methods of a class, `forEach` and
other callbacks, object or field results, module-level constants, and matchers
redefined or tests skipped by a runner setup file or an imported helper.

### Loop-count witness among module siblings (#18313)

The bounded node:test retry-loop count witness reads the exact retry owner
inside its module, not only a file that is exactly the owner. The module holds
that owner as one exported function; every other top-level statement must be
an inert sibling by the same whitelist as the counted removal witness above
(imports that bind at least one name and are not namespace imports, and
function, class, variable, type alias and interface declarations, optionally
exported). Admission is structural as well as textual, because module load
runs code: a variable initializer must be an inert expression (literal,
identifier, function or arrow expression, or an object, array, template,
unary or type-wrapped form of those, with no call, `new`, assignment, update,
`await`, `this`, member access, spread or tagged template); a class must carry
no decorator (on the class or a member, including one written before `export`),
no static block, no accessor, no `extends` clause (a non-constructor heritage
throws at load) and no non-inert field initializer or computed key;
destructuring declarations are refused. Inert also excludes implicit
conversion and load-time throws: a template interpolation, the operand of unary
`+`, `-` or `~`, and a computed key coerce their value, which can run an
object's `toString`, `valueOf` or `Symbol.toPrimitive`, so each must be a
primitive literal form (`+` also refuses a BigInt, which throws). An identifier
read at load must already be initialized: an import, a function declaration,
`undefined`, `NaN`, `Infinity` or a name an earlier admitted sibling declared.
Any other name can throw a `ReferenceError` (temporal dead zone or an
undeclared global) when the test imports the module. Imported
modules are not evaluated by this check: a named or default import of a module
with load-time side effects is a residual the whitelist does not see. A sibling naming the
owner or `eval`, `exports`, `module` or `require`, spelling a name with a
unicode escape, running code at load, re-exporting, default exporting or
failing to parse keeps the `static_unknown` abstention. Comments are not
statements and never matter.

### Counted removal receiver witness (#10157)

This bounded successor to #9667's removed-call rule 19 adds call-deletion
credit for a whole `receiver.method(...)` statement replaced by `void local;`.
The complete file diff must contain exactly one removed line and one added line
at the same replacement coordinate. Multi-edit files and unavailable full diff
facts withhold this bounded credit, so multiple old invocations cannot borrow
a count-of-one witness from a replacement owner with no calls.
A direct imported owner must run on a straight-line path after a `node:test`
spy registration and before an exact positive count of one. The receiver is
either a parsed const object passed in the receiver parameter position, or
a direct exported const binding with an unshadowed named import resolved to the owner's complete module identity
through the existing import resolver. Parsed declarations handle legal
whitespace. Reassignment, enclosing shadows, reset/restore, intervening calls,
conditional execution and unresolved identity withhold this additional credit.
The owner module holds the direct exported function and, when the receiver is
a module object, that one exported const object. For #18313 comments, imports
and other inert top-level declarations (function, class, variable, type alias
or interface declarations, optionally exported) may sit beside them, provided
their text names neither the owner nor the receiver, none reaches for
`eval`, `exports`, `module` or `require`, spells a name with a unicode escape,
or is a namespace or side-effect-only import, and the structural rule above
(inert initializers, no decorators or static blocks) holds. Expression statements (code that runs at load),
re-exports, export lists, default exports, enums, a second receiver
declaration and any sibling that mentions the owner or receiver keep the
conservative verdict. The test file contains only trusted imports and one
direct, two-argument `test` registration with a literal title. Extra
setup/imports, suites and sibling tests are outside this bounded witness.
Nonreceiver arguments must be primitive literals; owner statements cannot
replace the receiver or invoke opaque code. Removed-call identifier arguments
must be initialized parameters or admitted earlier locals at the unique changed
statement; unknown and later bindings withhold credit. The selected mocked
method must exist exactly once. A default spy admits only a synchronous,
nonthrowing no-op original (no default/destructured/rest parameters or opaque
statements); an explicit admitted no-op replacement can bypass the original
body check, but cannot supply a missing method. This does not change generic
call-count oracle projection (#10174).

### A fulfilment handler no tested input runs (#21650)

A changed line in the handler of `p.then(handler, ..)` is not observed when
every related test call passes `p` a rejected promise: it reads
`reachable_unrevealed` with infection `no`, never `exposed` or
`weakly_exposed`. The rule needs all of the following, and otherwise keeps the
earlier reading. `p` is a plain owner parameter the owner mentions only as that
receiver, so no `catch`, `finally`, earlier `then`, `await` or reassignment
sits before the call. The owner is a top-level `function` or `const` binding,
never a class or object method. `handler` is an inline function in the first
argument, and the changed line lies inside it, or the one-line replacement
changed nothing outside it. Every enumerated call passes `Promise.reject(..)`,
written in place or bound once to a `const` in the test body, with no spread
argument at or before it. The test file binds no `Promise` value of its own,
does not patch it and holds no `'Promise'` string. The finding speaks only of
the calls read; it states no runtime outcome.

"Every call" reaches past the related tests. Every test body of a related test
file may name the owner only as a plain call: `.call`, `.apply`, an alias, a
callback hand-off (`xs.map(run)`), a computed member or a dynamic import keeps
the earlier reading, and so does a sibling call that may fulfil. The owner's
own module may name it only to declare and export it. No other module of the
workspace may have a specifier (import, re-export, `require`, `import()`,
`importActual`) that resolves to, or may resolve to, the owner's module,
whatever it binds, and the workspace must have been read completely. A
computed `import()` or `require()`, a module glob, `createRequire`, `require`
passed as a value and an unparsable module count as ones that may. A specifier
that resolves to no workspace file may be the owner's module unless it names a
Node builtin or a registry dependency of a `package.json` at or above the
importer and no `paths` key claims it.

Limits: not seen are a file the adapter does not analyze; a `Promise` patch
outside the related test files; an alias the adapter cannot read (bundler
configuration, an unread `paths`) spelled like a declared dependency or a
builtin; and a loader reached under another name with a non-relative
specifier. A `.catch` handler that only fulfilling inputs reach is not read.

## Required Evidence

- Each Problem table row reads as the acceptance examples state, in JSON
  `class`, `related_tests[]` and `evidence`.
- Rules 2 to 6 and rule 8 move no finding to a stronger class. Golden
  drift lists every finding that moved and why. The RIPR-SPEC-0097
  fixture `typescript_tothrow_exact_oracle` does not move: its change
  (`input === ""` to `input.trim() === ""`) is not message-only, so its
  class, string and object payloads all stay `exact_error_variant`.
- Rules 1, 7, 10, 11 and 20 move a finding to a stronger class only for an
  awaited root (rule 1), an alias-rename local (rule 7; via
  RIPR-SPEC-0251, also a renamed default import), a literal
  chai or `node:assert` message check (rule 10), a substring rejection regex the change separates (rule 20)
  or an inline literal table row (rule 11).
- Rule 8 is the only path to a TypeScript `static_unknown`, and an
  `exposed` finding never carries `typescript_mock_only_observer`.
- No TypeScript finding has class `reachable_unrevealed`, except the
  unrun `.then` handler below (#21650).
- The value-family guard keeps the one-hop local credit
  (`const r = price(150); expect(r).toBe(130)` stays `exposed`).

## Non-Goals

- No general exception or promise-rejection analysis in finalizers. Implicit
  expression failures and awaited rejections are outside the explicit
  completion-replacement scan described above (#8613).
- No collection of assertions inside nested callbacks or subtests,
  except the literal `forEach`, returned or awaited `.then` and awaited
  `t.test` forms of RIPR-SPEC-0246 rule 2.
- No resolution of custom matchers, `expect.extend`, or helper bodies,
  except a same-file strict-equality matcher (RIPR-SPEC-0262).
- No expected-value liveness check for ReturnValue or ErrorPath.
- No general infection or propagation model beyond the bounded rules above.
- No change to the per-test display oracle (filed separately).
- No new credit for a default-import local in the observation guard.
  Superseded by RIPR-SPEC-0251: a renamed default import of a
  default-exported owner from the owner's own module now counts as the
  owner; RIPR-SPEC-0095 still does not follow default imports through
  re-export chains.
- No change to Rust or Python oracle classification.

## Acceptance Examples

Base fixture unless stated: `src/lib.ts` is
`export function price(amount: number): number { if (amount > 100) {
return amount - 10; } return amount; }`, the diff changes `amount - 10`
to `amount - 20`, and `tests/lib.test.ts` has
`import { price } from "../src/lib";` and one `test("price", () => { ...
})` holding the snippet. `ripr.toml` enables `typescript`.

New examples are written as `- example `slug`: ...` items listed
alphabetically after the numbered ones (RIPR-SPEC-0245, acceptance example
keys); do not take the next number.

1. `expect(price(150)).toBe(130)`: `exact_value` / strong,
   `direct_owner_call`, `exposed` (unchanged).
2. `expect(price(150)).toBeGreaterThan(100)`: `relational_check` / weak,
   `weakly_exposed` (unchanged). `expect(price(150)).toBe(price(150))`:
   `relational_check` / weak, `weakly_exposed` (rule 9, #8713; measured
   `exact_value` / strong, `exposed` before implementation). The one-hop-local
   spelling `const a = price(150); expect(a).toBe(a)` reads the same.
3. `expect(price(150)).toMatchSnapshot()`: `snapshot` / medium,
   `weakly_exposed`, `typescript_snapshot_discriminator_unresolved`
   (unchanged).
   Amended by RIPR-SPEC-0258: with a committed
   `tests/__snapshots__/lib.test.ts.snap` holding the entry `price 1`, it
   reads `snapshot` / strong and `exposed`.
4. `price(150);` with no assertion: oracle `unknown`, `weakly_exposed`
   (unchanged; never `reachable_unrevealed`).
5. `expect(price(150)).not.toBe(150)`: `relational_check` / weak,
   `weakly_exposed`, no `typescript_oracle_helper_gated` (rule 2, #8712;
   before: `unknown` / unknown with that limitation).
6. `expect(() => price(150)).not.toThrow()`: `broad_error` / weak,
   `weakly_exposed` (rule 2, #8712; before: `unknown` / unknown).
7. `const expect = (x: unknown) => ({ toBe(_: unknown) {} });` at file
   level, then `expect(price(150)).toBe(999)`: no assertion, oracle
   `unknown`, `weakly_exposed` (today `exact_value` / strong, `exposed`).
8. `import { expect } from "chai";` and `expect(price(150)).toBe(130)`:
   no assertion, `weakly_exposed` (today `exposed`).
   `expect(price(150)).to.equal(130)` in the same file: `exact_value` /
   strong, `exposed` (unchanged).
9. `import { expect, test } from "vitest";` and
   `expect(price(150)).toBe(130)`: `exact_value` / strong, `exposed`
   (unchanged, inferred). The same with `@playwright/test` as the import
   source: `exposed` (unchanged, measured in review).
   `test("price", ({ expect }) => { expect(price(150)).toBe(130); })`:
   `exposed` (unchanged, measured in review).
10. `[150].forEach((v) => { expect(price(v)).toBe(130); });`: oracle
    `unknown`, `weakly_exposed` (unchanged). Amended by RIPR-SPEC-0246
    rule 2: the literal-array `forEach` body is collected, `exposed` when
    the assertion pins the changed value.
11. `if (ok) { expect(price(150)).toBe(130); }`: `exposed` (unchanged;
    the class does not move under #8714). Constant-literal conditions are
    decidable: `if (true)` always runs (benign), and assertions inside
    `if (false)` are withheld at collection because the branch never runs.
    A condition static analysis cannot evaluate (`ok`, a feature flag, an
    env read) keeps the credited assertion but the result now carries the
    `typescript_conditional_assertion_credit` limitation, naming the
    unevaluated condition and recording that the credited oracle may never
    execute (classification-neutral disclosure, #8714). Statements after an
    unconditional exit in the same statement list (`return`, `throw`,
    `break`, `continue`, a block holding one, an `if (true)` whose
    consequent exits, an `if (false)` whose alternate exits, or an `if`
    whose branches both exit) are dead code: their assertions are withheld
    at collection and cannot credit `exposed`, and the conditional-credit
    probe and walker stop at the same point so a dead `if (flag)` after
    `return;` produces no limitation. An undecidable one-sided exit
    (`if (skip) { return; }`) keeps the later assertion credited (#9003).
    Environment exception (#17987): a condition that reads the process
    environment (`process.env.*`, `process.platform`, `process.version`,
    `process.arch`, `os.platform()`, `os.arch()`, `os.type()`) selects
    whether the assertion runs from outside the test, so
    `if (process.env.RUN_SLOW) { expect(price(150)).toBe(130); }`,
    `if (!process.env.API_KEY) return;` followed by the assertion, and a
    `switch (process.platform)` arm are withheld at collection:
    `weakly_exposed`, with the `typescript_conditional_assertion_withheld`
    limitation naming the condition. The credit stays when both arms of
    the environment `if` hold an assertion, when the `switch` has a
    `default` and every non-empty arm holds one, when the guard throws
    instead of returning, and for assertions before the guard. A loop over
    an empty array literal (`for (const row of []) { ... }`) never runs
    and is withheld and named the same way. A condition on the test's own
    data (`if (result.ok) { ... }`) is unchanged: credited and disclosed.
    The disclosure also covers a data-conditioned early `return` followed
    by an assertion, and bodies asserting through `node:assert` or chai
    bindings. An AVA receiver assertion (`t.is`) under an environment
    condition is withheld without the named site.
    Nested forms (#18640): the environment `return` also withholds when
    it sits at any statement depth inside the statement before the
    assertion (`if (data) { if (process.env.CI) return; }`, a block, a
    loop body, a `switch` arm, `try`/`catch`/`finally`, or a data
    `return` under an environment `if`); a `return` in a callback or a
    nested function, a nested guard that throws, and a guard in a branch
    a constant condition never runs do not. An arm of an environment `if`
    or `switch` counts as asserting only when every path through it runs
    an assertion: `else if (x) { expect(...) }`,
    `else { if (x) expect(...) }`, an arm that returns on the test's data
    before its assertion, and an arm whose assertion sits in a loop, a
    `switch` or the body of a `try` that has a `catch` are withheld; an
    `if`/`else` whose arms both assert, a `try` body without a `catch`
    and a loop over a non-empty array literal whose body asserts on
    every path still count. A conditional `return` before the assertion
    withholds in the same way when its condition reads nothing the test file
    made (#23010): only literals, globals such as `Date`, and names the file
    imports, called or read whole (`if (load(0) > 0) return;`,
    `if (Date.now() > 0) return;`, `switch (load(0)) { case 1: return; }`).
    A condition on a value or function of the test file or on a member of an
    imported object is the test's own data and stays credited and disclosed;
    so does an assertion inside such an `if`. Not
    read: environment values reached through an alias or a helper, and an
    environment loop condition.
    A `try` is an unconditional exit too (#9138) when its finalizer
    exits, or when its block exits and it has no `catch` or its `catch`
    exits as well (`try { return; } finally { cleanup(); }`,
    `try { throw e; } finally {}`, `try { return; } catch (e) { return; }`);
    the assertion after it is withheld. Undecidable shapes keep the later
    credit: `try { if (x) { return; } } finally {}`, a `catch` that falls
    through (`try { return; } catch (e) {}`), and a finalizer whose exit is
    conditional. When the `try` block's FIRST statement is a non-throwing
    exit (a bare `return;`, a `return` of a plain literal, `break` or
    `continue`), nothing can throw into the `catch`, so the `catch` never
    runs and the `try` exits regardless of it (`try { return; } catch (e)
    {}`, #9150). Assertions inside that unreachable `catch` are withheld too, and
    its conditionals raise no credit gap. Any other first statement keeps the fail-closed catch
    requirement: `try { work(); return; } catch (e) {}`, `try { return f();
    } catch (e) {}` and `try { throw e; } catch (e) {}` stay credited.
    Assertions before the `try` and in its finalizer stay
    credited. The one shared predicate also bounds the conditional-credit
    probe and walker.
    The limitation is scoped to the tests the findings consulted (#11196). The
    walker records every unevaluated branch in a test file with the test
    registration calls enclosing it, and the outcome keeps a branch only when
    a registered test enclosing it is one a finding listed as a related test,
    or when no registered test encloses it (a hook, a helper, a describe-level
    branch). A branch inside a different test of the same file cannot hide the
    oracle of a consulted test, so `src/f.ts` pinned by an unconditional test
    does not read incomplete because `tests/mixed.test.ts` holds a different
    test with `if (ok) { expect(g(2)).toBe(4); }`; a finding that rests on the
    conditional test keeps the limitation. A gap without recorded sites and a
    file whose tests came from an expanded suite factory keep the whole file's
    disclosure. The scoping does not change any classification, and the
    gap-bound repair start still consults the unchanged completeness predicate.
12. `src/lib.ts` is `export function parse(s: string): string { if (s ===
    "") { throw new Error("empty"); } return s; }`, formatted with the
    `throw` on its own line, which is the changed line: `"empty"` changed
    to `"blank"`;
    test `expect(() => parse("")).toThrow("blank")`:
    `exact_error_variant` / strong, `exposed` (unchanged). With the old
    message `"not blank"` instead of `"empty"`: `broad_error` / weak,
    `weakly_exposed` (today `exposed`, inferred; rule 4: `"blank"` matches
    both messages).
13. Same change; `expect(() => parse("")).toThrow(Error)`: `broad_error` /
    weak, `weakly_exposed` (today `exact_error_variant` / strong,
    `exposed`). `toThrow(globalThis.Error)`: `broad_error` / weak
    (unchanged). `toThrow(TypeError)`: `broad_error` / weak (today
    `exact_error_variant` / strong): the change is message-only. With the
    change instead from `throw new Error("empty")` to
    `throw new TypeError("empty")`, `toThrow(TypeError)`:
    `exact_error_variant` / strong, `exposed` (unchanged). With
    `if (s === "") { throw new TypeError("empty"); }` changed to
    `if (s !== "") { throw new TypeError("empty"); }`,
    `toThrow(TypeError)` and `toThrow("empty")`: `exact_error_variant` /
    strong (unchanged): the change is not message-only. The class stays
    `weakly_exposed` (unchanged), because the changed line is a predicate
    and the seam family filter admits no error oracle for a predicate.
    With the throw line changed from `throw "empty";` to
    `throw new Error("empty");`, `toThrow(Error)`: `exact_error_variant` /
    strong, `exposed` (unchanged; the old side throws a primitive).
14. Same change; `expect(() => parse("")).to.throw("blank")` with chai
    `expect`: `exact_error_variant` / strong, `exposed` (today
    `broad_error` / weak, `weakly_exposed`; rule 10, #6686). With the old
    message `"not blank"`: `broad_error` / weak, `weakly_exposed`
    (unchanged). `to.throw(TypeError)` and `to.throw()`: `broad_error` /
    weak (unchanged).
15. Base change; only `expect(() => price(150)).toThrow("bad")`: class
    `weakly_exposed`; `related_tests[0]` reads `exact_error_variant` /
    strong (unchanged; display issue filed).
16. `src/lib.ts` adds `export default function round(n: number): number {
    return Math.round(n); }`. `tests/other.test.ts`:
    `import price from "../src/lib"; test("x", () => {
    expect(price(150)).toBe(130); });`: no owner-call relation,
    `no_static_path` (today `direct_owner_call`, `exposed`, measured with
    no default export).
17. `src/lib.ts` declares `export default function price(...)` with the
    base body. `import price from "../src/lib"` and
    `expect(price(150)).toBe(130)`: `exposed` (unchanged).
    `import cost from "../src/lib"` and `expect(cost(150)).toBe(130)`:
    `import_path_affinity`, `exposed` (RIPR-SPEC-0251; this spec read
    `weakly_exposed`).
18. `import { price as p } from "../src/lib";` and
    `expect(p(150)).toBe(130)`: `direct_owner_call` / high, `exposed`
    (today `weakly_exposed` with `propagation_unknown`).
19. Same import; `const r = p(150); expect(r).toBe(130);`: `exposed`
    (today `weakly_exposed`, inferred).
20. `const r = price(150); expect(r).toBe(130);`: `exposed` (unchanged).
21. `price(150); expect(1 + 1).toBe(2);`: `weakly_exposed`, observation
    limitation naming an unrelated expression (unchanged).
22. `src/lib.ts` is `export function add(a: number, b: number): number {
    return a + b; }`, changed to `a - b`; test imports `add` and runs
    `const address = "x"; add(1, 2); expect(address).toBe("x");`:
    `weakly_exposed` with the `propagation_unknown` observation limitation
    (today `exposed`).
23. `import test from "node:test";
    import assert from "node:assert/strict"; import { price } from
    "../src/lib"; await test("price", () => { assert.equal(price(150),
    130); });`: `exact_value` / strong, `exposed` (today
    `no_static_path`).
24. `jest.mock("../src/other");` and `expect(price(150)).toBe(130)`; the
    base `src/lib.ts` imports nothing: `exposed`, no
    `typescript_mock_only_observer`, and since #17574 no `mocked_module`
    limit, because `src/other.ts` is off the owner's path (before #17574:
    `static_limit_kind: mocked_module`, `gap_state: static_limitation`).
25. `jest.mock("../src/lib");` and `expect(price(150)).toBe(130)`: no
    trusted relation, `weakly_exposed` through `test_name`,
    `mocked_module` (unchanged).
26. `import * as lib from "../src/lib";`
    `vi.spyOn(lib, "price").mockReturnValue(130);`
    `expect(price(150)).toBe(130)`: `weakly_exposed`,
    `typescript_spy_fabricated_observer` (unchanged).
27. No static import; `const m = await import("../src/lib");`
    `expect(m.price(150)).toBe(130)`: `import_path_affinity`, `exposed`
    (unchanged).
28. `packages/a/package.json` is `{ "name": "a", "main": "src/lib.ts" }`
    with the base `src/lib.ts`; `packages/b/tests/x.test.ts` imports
    `{ price }` from `"a"` and asserts `toBe(130)`: `exposed` with no
    tsconfig flag, via the workspace package name (unchanged).
29. `import { price } from "@/lib"` with `resolve_tsconfig_paths = false` set explicitly (the default is on):
    `no_static_path`, `typescript_path_alias_unresolved` (unchanged).
30. `src/lib.ts` is `export function save(db: Db, v: number) {
    db.write(v + 1); }`, changed to `v + 2`; test
    `save(db, 1); expect(db.write).toHaveBeenCalledWith(3)`:
    `mock_expectation` / medium, `weakly_exposed` (unchanged). With
    `const db = { write: jest.fn() }` in the test, RIPR-SPEC-0247 rule 1
    reads `mock_expectation` / strong, `exposed`; amended 2026-10-15, so
    does `const db = makeDb();` through a test-file
    `function makeDb() { return { write: jest.fn() }; }` (RIPR-SPEC-0247
    decision 8).
31. `src/lib.ts` is `import { fee } from "./other";` plus the base
    `price`, whose line reads `return fee(amount - 10);`, changed to
    `return fee(amount - 20);`; the test
    has `jest.mock("../src/other", () => ({ fee: () => 5 }));` and
    `expect(price(150)).toBe(5)`: `static_unknown`,
    `static_limit_kind: mocked_module`, `gap_state: static_limitation`,
    `typescript_mock_only_observer` (today `exposed`, measured in review).
32. Same `src/lib.ts` and change; the test mocks `"../src/unrelated"`
    instead: `exposed`, no `typescript_mock_only_observer`, and since
    #17574 no `mocked_module` limit, because `src/unrelated.ts` is off the
    owner's path (before #17574: `static_limit_kind: mocked_module`).
33. Same `src/lib.ts` and change, two test files: `tests/a.test.ts`
    has no mock and `expect(price(150)).toBe(130)`; `tests/b.test.ts`
    has the example 31 `jest.mock` and `expect(price(150)).toBe(5)`:
    `exposed`, no `typescript_mock_only_observer`, because the unmocked
    file credits on its own (today `exposed` with it). Amended 2026-12-08
    (#17532): the mock is scoped to `tests/b.test.ts`, so the finding no
    longer carries `mocked_module`; the changed line's imported call keeps
    `static_limit_kind: missing_import_graph`. With only `tests/b.test.ts`:
    as example 31.
34. Same base `parse`, changed to `"blank"`, under `node:test` with
    `import assert from "node:assert";`: `assert.throws(() => parse(""),
    /^Error: blank$/)`: `exact_error_variant` / strong, `exposed` (today
    `broad_error` / weak, `weakly_exposed`; rule 10). With `/blank/`:
    `broad_error` / weak (unchanged; not anchored). With `/^Error:
    (empty|blank)$/`: `broad_error` / weak (unchanged).
35. An async owner `charge(n)` whose line `throw new Error("charge must be
    nonnegative")` changed to `"charge must be positive"`; test `await
    assert.rejects(charge(-1), { message: "charge must be positive" })`:
    `exact_error_variant` / strong, `exposed` (today `broad_error` / weak,
    `weakly_exposed`; rule 10). With `{ name: "Error" }`: `broad_error` /
    weak (unchanged; no `message`).
36. `src/steps.ts` returns `weightKg > 25 ? 900 : 400` where it returned
    `weightKg > 5 ? 900 : 400`, and the Playwright spec runs `await
    test.step("heavy", async () => { expect(shipping(20)).toBe(900); })`:
    `exact_value` / strong, `exposed` (`20` is between 5 and 25). The same
    with `shipping(30)`, `shipping(1)`, `toBe(123)`, `shipping(20) > 0`, a
    step that is not awaited or a `test` not imported from
    `@playwright/test`: `weakly_exposed`. `expect.soft(area(3, 4)).toBe(24)`
    reads as `expect(area(3, 4)).toBe(24)`, and `toThrow(/^not a count$/)`
    pins a literal `throw new Error("not a count")` message that became
    `"not a number"` (`/not a/` and `/^not a count$/i` stay broad).
37. `const rows = [[0, false], [4999, false], [5000, true], [12000,
    true]]; for (const [cents, want] of rows) { assert.equal(
    freeShipping(cents), want); }` against a changed `cents >= 5000`
    boundary: `exact_value` / strong, `exposed` through the rows 4999 and
    5000 (today `weakly_exposed`: the loop variable names no literal).
    Rows that sit on one side of the boundary, or a loop whose body can
    `break`, stay `weakly_exposed` (rule 11). A loop over an empty `const`
    table (`const rows: Array<[number, number, number]> = []`) runs no
    iterations and holds no assertions, so a change is not `exposed` through
    it (#9683); a `let` table or one read elsewhere keeps the loop's own
    assertion.
38. `src/parse.ts` throws `` new Error(`not a number: ${text}`) `` where it
    threw `` `not a count: ${text}` ``, and the Playwright spec runs
    `expect(() => parseCount("x")).toThrow(/^not a count: x$/)`:
    `exact_error_variant` / strong, `exposed` (the pinned text fits only the
    old pieces for some fill of `${text}`). With `/^something else$/`,
    `/not a count/`, `/^not a count: x$/i` or `toThrow("not a count: x")`:
    unchanged.
39. `src/soft.ts` returns `{ area: w * h, perimeter: 2 * w + h }` where it
    returned `perimeter: 2 * (w + h)`, and the Playwright spec runs
    `const d = dims(3, 4); expect.soft(d.area).toBe(12);
    expect.soft(d.perimeter).toBe(14);`: `exact_value` / strong, `exposed`
    (today `weakly_exposed`: only the unchanged `area` term reached the
    changed-value check). With only the `d.area` assertion: unchanged.
40. `src/rank.ts` `return score >= 90 ? "gold" : "silver";` changed to
    `"bronze"`; the only running test is `it("...", () => {
    expect(rank(90)).to.equal("gold"); })` and the silver assertion is
    `it.skip`: `weakly_exposed` (today `exposed`; rule 18 on the active
    test, the skipped one is already withdrawn). Corpus case
    `mocha-it-skip-sole-pin`.
41. `src/clamp.ts` `Math.min(hi, Math.max(lo, n))` changed to `Math.max(lo +
    1, n)`; tests `clamp(15, 0, 10)` and `clamp(5, 0, 10)`:
    `weakly_exposed` (today `exposed`; rule 18: both inputs give the same
    value on both versions). A test `clamp(-3, 0, 10)` keeps `exposed`.
    Corpus case `mocha-clamp-unexercised-lower-arm`.
42. `describeAttempt(attempt)` `attempt === 0 ? "first" : ...` with the
    `"retry"` text changed (or the test relaxed to `attempt <= 0`); one test
    calls `describeAttempt(0)` and the other starts with `t.skip("not
    ready")` before asserting: `weakly_exposed` (today `exposed`; rule 17
    withdraws the second test, rule 18 shows `describeAttempt(0)` agrees on
    both versions). Corpus cases `node-t-skip-inside-test` and
    `node-first-attempt-nonnegative-bound`.
43. `sender.send(orderId * 2)` rewritten as `sender.send(2 * orderId)`; test
    `const send = mock.fn(); mockedSend(4, { send });
    assert.equal(send.mock.callCount(), 1)`: `mock_expectation` / weak,
    `weakly_exposed` (the count does not see the argument; today
    `exact_value` / strong, `exposed`). `assert.deepEqual(
    send.mock.calls[0].arguments, [8])` keeps its reading.
44. `describeRange` throws `new RangeError("lo above hi")` changed to
    `new TypeError("lo above hi")` (corpus case `mocha-throw-class-changed`)
    or to `new RangeError("lo is above hi")` (corpus case
    `mocha-throw-message-reworded`); chai `expect(() => describeRange(4,
    1)).to.throw(RangeError, "lo above hi")`: `exact_error_variant` /
    strong, `exposed` (today `broad_error` / weak, `weakly_exposed`; rule
    10). With `to.throw(RangeError, "above")` on the reword, or
    `to.throw(Error, "lo above hi")` on the class change: `broad_error` /
    weak by rule 4 (both versions pass).
45. `slugify` changed from `.replace(/[^a-z0-9]+/g, "-")` to `"_"` (corpus
    case `node-match-anchored-slug`); `assert.match(slugify("Hello
    World"), /^hello-world$/)`: `exact_value` / strong, `exposed` (today
    `relational_check` / weak). With `/hello-world/`, `/^hello.world$/` or
    `/^HELLO-WORLD$/i`: `relational_check` / weak (unchanged).
46. `withRetry` ends `throw lastError;` changed to `throw new Error("other")`
    (corpus case `node-retry-last-error`); `await assert.rejects(withRetry(fn,
    2), /down/)`: `exact_error_variant` / strong, `exposed` (rule 20; today
    `broad_error` / weak). With `/other/`, or with a second `throw` in the
    owner: `broad_error` / weak.

- example `playwright-fixture-class-receiver`: `src/cart.ts` changes `add`'s
  `this.cents.push(amount)` to `amount + 1` (corpus case
  `pw-fixture-add-amount`), and `test/cart.spec.ts` has `const test =
  base.extend<{ cart: Cart }>({ cart: async ({}, use) => { await use(new
  Cart()); } })` with `test("lines add up", ({ cart }) => { cart.add(250);
  cart.add(150); expect(cart.total()).toBe(400); })`: the fixture builds a
  fresh `Cart`, so `cart.add` relates to the owner and `exact_value` /
  strong reads `exposed` (rule 23; today `no_static_path`). The same spec
  with the fixture also calling `seed(cart)` before `use`, or with a
  `test.use({ cart })` override: `no_static_path` (unchanged).
- example `playwright-fixture-reducer-seed`: the same `Cart`, with `total`'s
  `reduce((a, b) => a + b, 0)` changed to start from `1` (corpus case
  `pw-fixture-empty-total`), and `test("an empty cart totals zero", ({ cart })
  => { expect(cart.total()).toBe(0); })`: `exact_value` / strong, `exposed`
  (rule 23).

## Test Mapping

- #20484 (push into the returned array):
  `crates/ripr/tests/typescript_push_onto_returned_array.rs`, fixture
  `typescript_returned_array_push_unentered` and
  `typescript_returned_array_push_var_rebinding`.
- #17571 (rule 7a): `rtl_screen_query_tests.rs` and the fixtures
  `typescript_rtl_screen_query_changed_text` (`exposed`) and
  `typescript_rtl_screen_query_other_arm`,
  `typescript_rtl_screen_query_aria_label_name`,
  `typescript_rtl_screen_query_sibling_component`,
  `typescript_rtl_screen_query_prop_write`,
  `typescript_rtl_screen_query_owner_shapes` and
  `typescript_rtl_screen_query_skipped_or_replaced_query` (each `weakly_exposed`,
  honesty corpus `must_not_promote`).
- #17497 (changed join separator): for a synchronous function returning only
  `words.join("-")` or `words.join(joiner ?? "-")` on a `string[]` or
  `readonly string[]` parameter, an edit to the separator
  needs an exact expected string for a call that joins at least two literal
  strings. The fallback case also needs that same call to omit the joiner or
  supply a known nullish value. Empty and singleton arrays and explicit
  non-nullish joiners leave separator edits weakly exposed. An inline
  `test.each` tuple can supply the input and expected string together when the
  callback passes a literal array cell directly to the owner in one assertion.

- #21212 (one of several changed lines): when more than one code line of the
  owner's body changed (lines of the signature do not count) and the only thing the finding could say is that no assertion
  ties to this line, a strong exact assertion (`toBe`, `toEqual`,
  `toStrictEqual`, `node:assert` strict equality) on the whole result of an
  owner call makes the line `infection_unknown` instead of `weakly_exposed`.
  The finding names that test and credits nothing. The line stays
  `weakly_exposed` when it compares a parameter or a plain copy of one, when
  it asks what text one starts with, ends with or holds
  (`input.startsWith("data:")`), when it is an `if` on a parameter, its member
  or the negation of one, when
  it is an `if` on a local that holds such a comparison, when it is an `if`
  whose arm has a `throw` among its statements, when it is a `case` whose
  label no related test names in any spelling, when it runs only behind a
  condition (inside an `if`, `else`, `case`, `default` or `catch`), when the
  assertion reads anything but the whole result or expects only `true`,
  `false`, `null` or `undefined`, when the line is in a loop or a callback and
  the assertion expects only what an empty input leaves (`0`, `1`, `[]`, `{}`,
  `''`), when such a line's test passes no list or text with something in it,
  when an `if` holds its arm on its own line, when an earlier `return` of the
  owner gives the very literal the test expects, and when
  it is the owner's only changed line. Pinned by
  `crates/ripr/tests/typescript_rewritten_owner.rs`.
- #15285 case 4 (added input-class fallback): an edit that wraps a read in
  `|| d` or `?? d` changes behavior only on a falsy or nullish input, so an
  exact assertion on any other input passes on both versions. The finding
  reads `exposed` only when a related test's owner call is read as supplying
  that input class: a `null` literal; a falsy literal for `||` (not `NaN`, a
  global a test may shadow); and, only for an operand that reads a field or
  position, `void 0` or a readable literal whose target field or position is
  absent. A bare `undefined` is never a witness (#16136): like `NaN` it is a
  global a test may shadow. A fallback behind a short-circuit guard
  (`a && (b || 'd')`) is evaluated only for some guard values, so the operand
  alone is not read as supplied (#16136). A bare parameter never takes an
  omitted argument, which a parameter default would absorb on both versions. A
  variable, an unreadable literal (a spread, computed key, accessor,
  `__proto__`, escape, comment, template literal or non-canonical numeric key
  such as `0x10`), an `Object.prototype` member name, a later method or
  shorthand definition of the target key, an operand whose binding is written
  or shadowed before the read (in the body or by another parameter's
  default), and a guessed destructured field all withhold the witness. The
  advice names only input classes that change the result (not an empty
  operand when the fallback is `''`) and, when the owner writes the operand
  first, names that write instead of suggesting an input.
  A related test that names no such class still witnesses the edit when it
  shows the difference itself (#22621): the edit replaces one line, a strict
  comparison of the whole owner call (or of the local that holds it) with a
  written primitive runs unconditionally in the test, and running that call on
  both versions gives the expected value on the new version alone.
  `s === "a"` to `s === "a" || s === "c"` is so witnessed by
  `expect(f("c")).toBe(true)`, and not by `f("a")` or `f("abc")`. A call that
  the version reader does not run to its end, or that returns a promise, is no
  such witness. This reading counts `undefined`, `NaN` and an omitted argument
  for what the call receives, unless the test file binds such a global name. `crates/ripr/tests/typescript_added_operand.rs` holds the rows,
  each run with Vitest on both versions.
  `crates/ripr/tests/typescript_added_fallback.rs` runs the binary over the
  issue shape, each credited input class and its withheld twin, the operator
  and owner-form variants, the unreadable-literal, numeric-key, `NaN` and
  prototype controls, the member, spaced-member, pattern, nested-pattern,
  grouped, parenthesized-target, parameter-default and callback-shadowing
  writes, the bare-arrow call-then-write, same-spelled nested callback,
  field-fallback write, short-circuit guard and shadowable `undefined`
  controls (#16136), and the advice wording;
  `fixtures/typescript_added_fallback_populated_input`,
  `fixtures/typescript_added_fallback_member_write` and
  `fixtures/typescript_added_fallback_parameter_default_write` pin the rendered withheld
  findings against the credited control
  `fixtures/typescript_added_fallback_empty_input_control` in the
  cross-language evidence-promotion-honesty corpus.

- #18086 (namespace member chains):
  `crates/ripr/tests/typescript_namespace_member_chain.rs` runs the binary over
  `ns.a.fn()` and `ns.a.b.fn()` calls whose links are `export * as` namespace
  re-exports (also `import * as a; export { a }`), a decoy module exporting the
  same name, a missing link, a link that is an object value, and local-shadow,
  spy, assignment, optional-link, sub-namespace-alias, comment and string
  controls. Each link must resolve to a namespace re-export and the last name
  to the owner's own declaration; the relation is credited only to the
  declaring module. A function called through the chain stays `weakly_exposed`
  (`re_export_chain_followed`) until a chain-aware oracle credit exists. A
  class constructed through the chain (`new z.util.Cart().total()`) reads
  `exposed` (`direct_owner_call`): the namespace members carry the dotted
  chain and the constructed class is the owner's own, so it takes the ordinary
  direct-owner credit; a same-named class in another module stays
  `no_static_path`. A link that collides with an `export *` name stays
  `weakly_exposed`, and a link carrying `!` stays unrelated.

- #15939 (replaced owner function):
  `crates/ripr/tests/typescript_replaced_owner_function.rs` runs the binary over
  each replacement call in the test body, in a hook and at the top level, the
  hook-bound spy fabricated in the test, the named-import call beside a stubbed
  namespace, the `require` binding, the `default` member, and the call-through,
  other-member and other-target controls; `tests/function_replacement_tests.rs`
  pins the recorded entry forms;
  `fixtures/typescript_adversarial_stubbed_namespace_owner` and its control
  `fixtures/typescript_namespace_owner_call_through_spy` pin the rendered
  findings.

- #15622 (Deno registrations and `@std/assert`):
  `crates/ripr/src/analysis/language/typescript/tests_extract_tests.rs` pins
  each registration shape, the ignored/spread/unreadable refusals, the
  shadowed-namespace refusal, the unused-closure reach mask for every callback
  position, the std assertion grades and the look-alike, namespace, local and
  member-call refusals; `crates/ripr/tests/typescript_no_config_detection.rs`
  pins a zero-config `deno.json` run linking the `Deno.test`.

- #13592 (module-level `const` reached through a reader): `tests/module_value_read_tests.rs`
  pins the read-only allowlist, the shadowed, aliased, passed-along, `let`/`var`,
  assigned and module-mutated refusals of a value-read edge, the unused and
  uncalled-reader controls (`no_static_path`), and the called-reader
  `static_unknown` reading. Since #18675 the aliased, passed-along, assigned
  and module-mutated readers are closure entries, while shadowed, unused,
  comment and member mentions still add no entry.
- #18675 (module-private `const` read through an alias): `tests/private_value_alias_tests.rs`
  pins the scule-shaped `opts ?? DEFAULT` reader, a default parameter and a
  cast as closure entries reading `static_unknown` (exact or weak oracle), and
  the uncalled-reader, unexported-reader, shadowing-parameter, export-list,
  dynamic-code and same-name rebinding controls.
- #12950 (module value read by code that imports it): `tests/module_value_import_reader_tests.rs`
  pins the template, comparison, default-parameter, renamed, barrel,
  helper-hop and class-method readers as `static_unknown` under exact and weak
  oracles, and the shadowed, type-only, mocked, unreached-reader and
  imported-function controls. Fixture `typescript_imported_constant_read` reads
  `static_unknown` through the function that imports its constant.
- #18431 (exported value read by a same-module function): `tests/module_value_export_reader_tests.rs`
  pins the body, default-parameter and destructured-option readers as closure
  entries, the called-reader `static_unknown` reading, the uncalled-reader
  `no_static_path` control (an unexported alias is a closure entry since
  #18675), and the shadowing, member,
  `export { X }`, type-only, string/comment and same-name rebinding refusals.
  Fixture `typescript_module_value_unused` reads `static_unknown` through
  its called reader.

- #12950 (module string constant read through `${X}` or `+`):
  `crates/ripr/tests/typescript_module_string_read.rs` pins the exported-primitive
  `weakly_exposed` reading for the template and concatenation shapes, the
  full-value assertions (never unreached), the `no_static_path` controls for
  an uncalled private reader and a compound assignment, and the
  `static_unknown` controls for a tagged template (#18675) and an exported
  object or `let` (#18431).

- #15928 (built values and function references): `tests/built_value_entry_tests.rs`
  pins the constructing entry, the class's callees, the arrow form, the
  parameter, local, passed-along and unconstructed refusals, module-level
  writes outside the building function, the same-name member, the synchronous
  callback methods against stored and deferred references, and the
  `static_unknown` and `no_static_path` readings;
  `fixtures/typescript_built_class_entry_reach` pins the rendered check.

- #17560 (members of an exported class): `tests/exported_class_entry_tests.rs`
  pins the constructor, method and getter entries, the `extends` class, the
  method no test calls, the static method, the setter, the replaced member and
  the fabricated class;
  `fixtures/typescript_exported_class_member_entry` pins the same-module
  constructor and cross-module getter readings (`static_unknown`) and
  `fixtures/typescript_exported_class_member_unreached` the uncalled method,
  static method and setter (`no_static_path`).

- #15928 (methods of a module-private class): `tests/plain_class_entry_tests.rs`
  pins the constructed method, the sibling called on `this`, the function only
  a method calls, the hop bound, the method off the call path, the parameter,
  local-class, stored-instance, method-reference, namespace and string
  refusals, the replaced, aliased, typed, re-exported and subclassed class,
  the field, accessor, constructor and member-assignment refusals, the
  deferred `this` call, the parameter default of an arrow never called (typed
  or not) against the default of a synchronous callback, the async and
  annotated callbacks, the returning constructor, and the `static_unknown`
  and `no_static_path` readings;
  `fixtures/typescript_plain_class_entry_reach` pins the rendered check.

- #10314 (decorated-method reach, constructor spellings): `crates/ripr/src/analysis/language/typescript/tests/decorated_reach_tests.rs`
  pins `aliased_constructor_import_credits_the_return_edit` (a named-import alias
  such as `import { Ledger as Book }`) and
  `default_exported_class_credits_the_return_edit_under_any_local_name` (an
  `export default class` imported under any local name), beside the existing
  shadowed-or-replaced-receiver control that keeps a rebound name uncredited.

- #14241 (rule 5, class exported as default by a later statement):
  `crates/ripr/src/analysis/language/typescript/tests/default_class_declaration_tests.rs`
  pins both separate-statement spellings and any import local name as related,
  beside the controls that stay unrelated: another module's default, a named
  import of a default-only class, a class that is not the default, a rewritten
  class binding, and a type-only default export. A class with a named export as
  well keeps its named-import relation.

- #16252 (rule 19, inline whole-export class):
  `crates/ripr/src/analysis/language/typescript/tests/commonjs_inline_class_tests.rs`
  pins every method of `module.exports = class Cart {...}` as an owner and a
  whole-module `require` under any local name as related, beside the controls
  that stay unrelated: named, default-named and ES imports, another module, a
  named export beside the class, an ambiguous whole export, a rebound or
  shadowed require local (an anonymous class relates since #16349). End-to-end `analyze_diff`
  cases pin that a changed method yields a finding, a static method relates
  only through the whole-module binding, and an instance field shadows a
  sibling-called method.

- #16261 (rule 26, overwritten class method):
  `crates/ripr/src/analysis/language/typescript/tests/overwritten_method_tests.rs`
  runs `analyze_diff` on a declared class, an ES default class and an inline
  `module.exports = class` that define `total` twice: a change to the earlier
  body relates to no test and a change to the later body keeps its relation.
  A later quoted or bracketed string key overwrites as well, and the finding on
  an overwritten body names the later definition in its guidance. Controls
  that keep their relation: a getter beside its setter, an instance method
  beside a static member of the same name, and an implementation after
  TypeScript overload signatures.

- #16275 (rule 27, CommonJS named-export class expression):
  `crates/ripr/src/analysis/language/typescript/tests/commonjs_named_class_export_tests.rs`
  pins the owner shape (class name is the property, not the inner id) for
  `exports.Cart = class` and `module.exports.Cart = class`, and runs
  `analyze_diff` to show a named `require` relates a changed method while an
  inner-id import and a sibling export stay unrelated. A later assignment of the
  slot (class, empty class, `null`) drops the earlier class, a function export
  reassigned to `null` drops as well, an earlier hoisted `exports.Cart = void 0;`
  does not, a whole-module function keeps its owner beside a same-named class
  property, a changed `#private` method of either CommonJS class shape yields a
  finding, and the field and repeated-name guards key the class by the
  property.
- #16353 (getter read off a fresh instance):
  `crates/ripr/src/analysis/language/typescript/tests/inline_new_getter_read_tests.rs`
  runs `analyze_diff` on a changed getter read as `new Cart(100).total`, through
  `?.`, wrapped across lines and chained (`.total.toFixed(0)`): each relates,
  as does the named-receiver control. A longer property (`.totalPrice`),
  another class's same-named getter, the read inside a comment or string, a
  spied getter, an assignment through the fresh instance and a `delete` of the
  member (fresh instance or receiver; a `delete` does not run the getter) stay
  unrelated, and so does a bare read of an ordinary method, which does not run
  it.
- #16306 (rule 28, field-shadowed class method):
  `crates/ripr/src/analysis/language/typescript/tests/field_shadowed_method_tests.rs`
  runs `analyze_diff` on a method shadowed by an instance field before or after
  it, a bare field, a quoted field key, an ES export and a static field beside a
  static method: each relates to no test, the owner is marked `FieldShadowed`,
  and the guidance names the field. Controls that keep their relation: no
  field, a field of another name, a static field beside an instance method, a
  `#private` field, a TypeScript `declare` field, and a field bound or read
  from the method itself (instance and static). A test that also imports a
  same-named package symbol keeps the field guidance. Each test body asserts
  the runtime value (the field's for a shadowed case, the method's for a
  control).
- #22263 (rule 29, static method replaced by a loaded module, a setup file or
  `Reflect.set`): `crates/ripr/tests/typescript_loaded_static_member_write.rs`
  runs `ripr check` on each form and on writes that cannot reach the call.
- #18873 (rule 29, prototype write in a loaded module):
  `crates/ripr/tests/typescript_loaded_module_prototype_write.rs` runs
  `ripr check` on a class whose method a plugin module patches, loaded by a
  side-effect import, a `require` or `import()` in the test body, a helper and
  an index re-export, in each literal write form, with controls that stay
  `exposed` (another member, a plugin the test file does not load, a class
  the module declares itself).
- #16314 (rule 29, replaced class method):
  `crates/ripr/src/analysis/language/typescript/tests/replaced_method_tests.rs`
  runs `analyze_diff` on a method replaced by a constructor `this.total = ...`
  (an arrow, or a read of another object's member), a top-level
  `Cart.prototype.total = ...`, a static `Cart.total = ...` and a constructor
  replacement in an ES-exported class, plus the three receivers behind a
  TypeScript `as any` cast in a `.ts` file: each relates to no test, and the guidance
  names the assignment and keeps the method through the same receiver
  (`this.total = this.total.bind(this)`, `Cart.prototype.total =
  wrap(Cart.prototype.total)`). A wrapper that
  calls a different saved method still replaces. Controls that keep their
  relation: no assignment, a constructor self-bind (dotted or bracketed), a
  saved original in the constructor, a constructor parameter default
  (`constructor(original = this.total)`) or at the top level, a prototype or static
  wrap of the same member, a conditional constructor assignment, one after an
  early `return`, assignments of another name, assignments of the other
  placement, and a write to a local named like an inline
  `exports.Cart = class {}`, including one beside a declared `class Cart`
  whose own method the write does replace. The owner is marked `Replaced`, while a
  constructor assignment to an accessor leaves the setter and getter as they
  are. Each test body asserts the runtime value.
- #19460 (rule 29, source prototype write; rule 19, writes beside a class
  whole export):
  `crates/ripr/tests/typescript_class_source_prototype_writes.rs` runs
  `ripr check` on a `module.exports = Negotiator;` class whose source file
  replaces `first` through `Object.assign`, `Object.getPrototypeOf(..)[k]`
  (before and after the export line), a computed or string-literal key, a
  prototype alias, `Object.defineProperty` and a destructured `prototype`:
  each reads `no_static_path` and names the prototype write. Controls that
  keep `exposed`: no write, a write naming another member, a
  `setPrototypeOf(this, ..)` in the constructor, prototype reads, a static
  property before or after the export line, and a second named export. A
  named `require` beside a static property or second export is not credited;
  a class exported under its own name keeps its named reading; a
  `module.exports.prototype` write, a `default` property, a compound static
  write and an export read stay `no_static_path`. Runtime columns (Jest 29.7,
  Vitest) are in the test comments. The fixture
  `fixtures/javascript_class_source_prototype_assign_withheld` and its
  honesty-corpus case pin the `Object.assign` row at `no_static_path`.
- #19486 (rule 29, prototype escapes and late aliases): the same test file
  runs fifteen more source spellings that replace `first` (a prototype as a
  call argument in three positions, through an alias and through
  `Object.getPrototypeOf`, a prototype or the class in an array literal, the
  class as a call argument or through a variable, a late alias, `__proto__`,
  `.constructor.prototype`, `Object.getPrototypeOf(x).first` and
  `this.prototype.first` in a static): each reads `no_static_path` and names
  the prototype write. Seventeen controls keep `exposed`: the same spellings
  naming `other`, a late alias that only reads, a class handed to a call
  that writes no prototype member, and prototype reads (`Object.keys`,
  `Object.getPrototypeOf`, one-argument `Object.create`, `Object.freeze`, a
  comparison, an `if` condition, `typeof (...)`). Jest 29.7 and Vitest
  old/new columns are in the test comments. The fixture
  `fixtures/javascript_class_source_prototype_escape_withheld` and its
  honesty-corpus case pin the `patch(Negotiator.prototype)` row at
  `no_static_path`.
- #16349 (rule 19, anonymous default class):
  `crates/ripr/src/analysis/language/typescript/tests/anonymous_default_class_tests.rs`
  runs `analyze_diff` on a method of `export default class {}` (also
  `extends Base`) and `module.exports = class {}`: a default import or
  whole-module `require` under any local name relates, while a named import or
  `require`, a default-named `require` and a named export beside the inline
  class stay unrelated; owner extraction names the members `default` and leaves
  a named or non-default anonymous class alone. A method the constructor
  replaces stays unrelated (rule 29), and a computed instance field blocks the
  edge from a sibling that calls the method, in both forms; the field inventory
  keys such a class by `default`, and two anonymous default classes in one file
  repeat that name. `commonjs_inline_class_tests.rs` now credits the anonymous
  inline class through a whole-module `require`.
- #16365 (rule 19, TypeScript `export =` and `import x = require()`):
  `crates/ripr/src/analysis/language/typescript/tests/export_equals_tests.rs`
  runs `analyze_diff` on a changed line of an `export = Cart;` class and an
  `export = total;` function: `import x = require(...)` and `const x =
  require(...)` relate (and an ES default import of the function), as do
  members read off an `import lib = require(...)` namespace (`lib.total(...)`
  of `export = { total }`, `new m.Cart()` of a named export). An ES default
  import of the class, another function as the export, a `module.exports`
  write beside `export =`, a class rewritten after the export, a type-only
  import and an import spelled only in a comment stay unrelated. A parse test
  pins that only one identifier `export =` with no ES export beside it is a
  target. Through a TypeScript barrel, `export =` of an import-equals local,
  of a `require()` local or of an inline `require()` forwards to the owner,
  while a barrel that also writes `module.exports` (a forward TypeScript's
  trailing `export =` overwrites) or forwards another module does not.
- #16366 (rule 19, sibling of a whole export):
  `crates/ripr/src/analysis/language/typescript/tests/commonjs_unexported_sibling_tests.rs`
  runs `analyze_diff` on a function beside `module.exports = other;` (and a
  class export, and TypeScript `export = other;`): a named, member or
  namespace binding of it stays unrelated, while `module.exports.total =
  total`, `other.total = total`, `Object.assign(other, { total })`, an
  object whole export, an object bound to the export name, a static field, a
  class with heritage and a write through an alias keep the relation. Owner extraction marks the sibling
  only without a named export or ES export statement.
- #16369 (rule 19, CommonJS entries):
  `crates/ripr/src/analysis/language/typescript/tests/commonjs_helper_reach_tests.rs`
  runs `analyze_diff` on a private helper called by the module's export: the
  ESM reference, an object whole export (named, namespace member and renamed
  key), `exports.other`, a property after a whole write, a declared, inline
  function and inline arrow whole export and TypeScript `export =` each relate
  by `helper_owner_call` at `static_unknown`. A helper the export does not
  call or shadows, an old key name, two or nested whole writes, a detached
  `exports` write, a property replaced by a later whole write, a reassigned
  whole export, a slot or object key written twice, a spread, an
  `Object.assign` onto `exports`, a local rebound before its export and a
  named binding of a whole function stay `no_static_path`. A parse test pins
  which export shapes are read.
- #17783 (rule 19, inline CommonJS function exports):
  `crates/ripr/src/analysis/language/typescript/tests/commonjs_inline_export_tests.rs`
  pins `exports.parse = function` as an entry reading a private value, a slot
  the file writes twice as no entry, and a private `var` read by the inline
  export at `static_unknown` with its test while a rebound `var` stays
  `no_static_path`. `module_value_read_tests.rs` pins `let`/`var` readers and
  the rebinds that withdraw them. Fixtures
  `javascript_commonjs_inline_export_private_value_reached` and
  `_reassigned` hold the same pair end to end.
- #17992 (rule 19, rebound export names):
  `crates/ripr/src/analysis/language/typescript/tests/commonjs_rebound_export_tests.rs`
  runs `analyze_diff` on an edited `function price` whose export name is
  bound to another value (object entry, later member write, second `exports`
  write, inline arrow, whole object after a named write, conditional, ESM
  specifier): each reads `no_static_path` with no related test, while an
  export bound to `price` itself (shorthand, explicit entry, named write, two
  writes of itself, a rebound sibling, an ESM specifier) stays `exposed`.
  `rebound_export_names/tests.rs` pins which writes rebind a name. Fixtures
  `javascript_commonjs_export_rebinds_declared_name` and its control
  `javascript_commonjs_export_binds_declared_name`.
- #16370 (runner bound by `import x = require()`):
  `crates/ripr/src/analysis/language/typescript/tests/import_equals_runner_tests.rs`
  runs `analyze_diff` on a TypeScript test file whose runner is
  `import test = require('tape')`, or a `node:test` namespace bound by
  `import runner = require('node:test')` and picked by destructuring or by
  member: each reads `exposed` like its `const ... = require()` reference. A
  file that declares its own `require`, a written namespace and an inactive
  member pick stay `no_static_path`, and a renamed pick off a type-only
  `import type runner = require()` registers nothing while its value twin
  reads `exposed`.
- #16436 (a default runner bound under a suite spelling; registration fact in
  RIPR-SPEC-0027): `a_default_runner_named_like_a_suite_registers_its_tests`
  in the same file reads `exposed` for `suite`/`describe` bindings of a tape
  or `node:test` default (bare, `.only` or inside a `describe`) and for a
  genuine Vitest `suite`, and `no_static_path` for mocha's default, `.skip`,
  a suite-level shadowing local and `import { test as describe }`.
- #16431 (renamed default runner binding; registration fact in
  RIPR-SPEC-0027):
  `crates/ripr/src/analysis/language/typescript/tests/renamed_default_runner_tests.rs`
  runs `analyze_diff` on a test registered through `check`, a tape default
  bound by `require()`, import-equals or an ES default import, and through
  renamed ava and `node:test` default imports: each reads `exposed` like the
  `test` reference, as do `import { default as check }` and a call inside a
  suite. A written binding, a destructured CommonJS `default` (with or
  without a fallback), a suite-level shadow, mocha's and node-tap's defaults,
  a local module's default and `check.skip(...)` stay `no_static_path`.

- #11196 (rule 11, object rows): `tests/object_row_tests.rs` pins the per-row
  literal assertions for the `for...of` and `test.each` object-row forms and
  their refusals (a row missing the key, an identifier, call, spread, template
  or computed cell, a touched, aliased, exported, derived, `let` or late table,
  a bare, computed or optional row read, a shadowing parameter, a sibling
  statement in the loop). `app/tests/typescript_table_row_packets.rs` runs the
  production `check` path; fixtures `ts_table_row_expected_credit` and
  `ts_table_row_expected_refused` pin the credited and refused sets.

- #12253 (rule 11, quoted words): the table-row text guard refuses `eval`,
  `with`, `Function`, `arguments` and `this` as code. A text that parses is
  judged on its syntax tree (identifiers, property names, `this`,
  `new.target`, `with`), so the same words in a title, string or comment no
  longer unresolve the table; a text that does not parse keeps the
  whole-word check, which refuses them anywhere. A computed member key
  (`globalThis["eval"]`, `globalThis["eval" + ""]`) is a route when a string
  or template text inside it holds one of the words. `for...of` tables parse
  the test-body statement list and loop-body block when the text parses, with
  the same whole-word backstop when it does not (#12572). Unit
  `row_text_guard_refuses_hidden_mutation_routes_outside_quotes`,
  `statement_list_guard_ignores_quoted_with_and_refuses_real_routes`, and
  `table_loop_tests::loop_title_quoting_with_resolves_rows`; fixtures
  `ts_table_row_quoted_words_credited` and
  `ts_table_loop_quoted_words_credited` pin credited quoted words and refused
  real routes.

- #9683 (rule 11, empty table): `tests/table_loop_tests.rs` pins that an empty
  `const` table holds no assertions and a `let` table does not. Corpus row
  `ts-trap-empty-table` moves from credited to gap.

- #9533 (rule 11, loop form): `crates/ripr/src/analysis/language/typescript/tests/table_loop_tests.rs`
  pins the per-row assertions and the fail-closed fallbacks (a non-literal
  cell, a table read elsewhere, a `let` or late table, a row of the wrong
  length, an early exit, a branch in the body, a non-block body). Corpus row
  `ts-grid-boundary-table` moves from gap to credited.

- #9684 (decision 22): `tests/mock_call_count_tests.rs` pins the call-count
  reading and its controls. Corpus row `ts-trap-mocked-send` moves from
  credited to gap. #10174 adds runtime-labeled alias, optional-chain and
  computed-key rows plus an argument-pin control, live golden fixtures and
  independent RIPR-SPEC-0108 invariants. The count-only rows move from
  credited to gap; the argument pin keeps credit. No coverage floor changes.

- #10157: `call_removal_tests.rs::counted_removal_receiver_identity_controls`
  covers the four executable controls from #9667 comment 6371144187 and the
  passed-parameter and same-module positives. `counted_removal_refuses_unresolved_execution`
  covers wrong arguments, resets, conditional registration and zero counts.
  The same module's remaining tests pin early returns/default parameters,
  opaque reads, export aliases, mock API replacement and registration argument
  effects; `counted_removal_retained_corpus_shape_is_exposed` reuses the retained
  corpus source and test without rewriting their spy. The target-method and
  removed-argument regressions pin throwing/absent/duplicate methods, imported
  and parameter receivers, valid explicit replacements, and earlier/later local
  bindings. Four dedicated call-removal fixtures also pin `weakly_exposed` in
  the cross-language evidence-promotion-honesty corpus.

- #9435 (rule 15): `crates/ripr/src/analysis/language/typescript/tests/returned_dataflow_tests.rs`
  pins each shape's credit and the fallbacks that reach the rule (a weak
  oracle, a curried or comparing arrow, a branch, a second return, another
  write, an unselected or aliased arm, a prefix or unreached generator
  sequence). Corpus rows `shape-arrow-const-export`,
  `shape-reduce-initial-value`, `shape-class-method-compound-assign`,
  `shape-enum-branch-weight` and `shape-generator-upper-bound` move from
  gap to credited.
- #9624 canonical member provenance:
  `crates/ripr/src/analysis/language/typescript/tests/enum_member_tests.rs`
  pins exact/renamed/namespace imports, canonical named/star/imported-local
  re-exports and a third-module owner import against different bindings,
  missing declarations, scope shadows, mutations and escapes. Its unchanged
  arm returns the old changed-arm value, so a wrong-binding test can pass both
  versions without becoming a dead expected-side control. The shared honesty
  corpus pins a wrong-export negative and a canonical-alias positive.
- #7315: `crates/ripr/src/analysis/language/typescript/rejection_equality_tests.rs`
  pins literal rejection equality, resolved-value domain separation,
  unshadowed runner imports and unchanged unresolved forms. Fixture
  `fixtures/typescript_rejects_literal_equality` exercises the real CLI;
  the shared evidence-promotion honesty corpus pins both verdict directions.
- `crates/ripr/src/analysis/language/typescript/tests_extract_tests.rs`:
  `awaited_roots_retain_call_identity_and_complete_extraction` and
  `awaited_unwalked_root_keeps_the_partial_extraction_disclosure` cover rule 1.
- `crates/ripr/tests/cli_smoke/javascript_awaited_roots.rs`: the pinned Nano ID
  consumer covers bare/awaited registration parity, exact/smoke oracles,
  qualification options, assertion and runner shadows, sibling-suite isolation,
  callable local imports, unsupported registration positions,
  and byte-identical upstream provenance through the actual CLI.
- `fixtures/javascript_awaited_registration`: genuine JavaScript production
  source with a separately authored Node consumer and independent runtime contrast.
- Existing: `crates/ripr/src/analysis/language/typescript/tests.rs`:
  `ts_returnvalue_unrelated_strong_assertion_downgrades`,
  `ts_returnvalue_owner_aliased_local_observation_stays_exposed`,
  `ts_returnvalue_unrelated_aliased_local_observation_downgrades`,
  `ts_fieldconstruction_unrelated_strong_assertion_downgrades`,
  `ts_swallowed_console_log_exposed_downgrade`,
  `extract_tests_maps_class_tothrow_to_exact_error_variant_oracle`,
  `extract_tests_keeps_lowercase_ident_tothrow_broad`,
  `find_related_tests_matches_named_import_alias_calls`,
  `find_related_tests_module_value_use_enclosing_scope_shadow_negatives`,
  `find_related_tests_module_value_use_masking_only_negatives`,
  `default_import_does_not_credit_named_non_default_owner`,
  `overcredit_4103_spy_fabrication_blocks_owner_credit_and_names_limitation`.
- `crates/ripr/src/analysis/language/typescript/tests/default_object_member_tests.rs`
  pins decision 15: the credited shorthand and same-name forms, every object
  shape that could replace the member, and every test use of the default
  import other than a member call. The corpus case
  `jest-mined-default-export-object` reads `credited`.
- `crates/ripr/src/analysis/language/typescript/tests/function_reference_callback_tests.rs`
  pins rule 12 and decision 16: the credited forms (declared first, hoisted,
  async, `.only`, inside `describe`) against every mention, signature and
  registration shape that must stay unresolved. The corpus case
  `jest-mined-test-fn-reference` reads `credited`.
- `crates/ripr/src/analysis/language/typescript/tests/suite_factory_tests.rs`
  pins rule 13 and decision 17: calls that read like the written-out suite
  against every factory shape, extra mention and argument form that must stay
  unexpanded, and the snapshot count, partial-extraction disclosure and
  evidence pointer of an expanded call. The corpus case
  `jest-mined-suite-factory` reads `credited`.
- #9496: `crates/ripr/src/analysis/language/typescript/assertion_form_tests.rs`
  pins rules 10 and 20 end to end (chai class and message, anchored
  `assert.match`, substring `rejects` regex)
  with a discriminating negative each; `error_payload_guard.rs` unit tests pin the readers. The corpus cases
  `mocha-throw-class-changed`, `mocha-throw-message-reworded`,
  `node-match-anchored-slug` and `node-retry-last-error` read `credited`.
- #10170: the same `assertion_form_tests.rs` pins rule 20's whole-owner
  lexical scan: nested callback calls and later nested throws withhold credit,
  an uncaught parameter callback withholds credit despite another caught call,
  and a neighboring owner before or after the changed owner does not affect
  its guard. Matched positive controls keep credit. The forwarded-local
  controls require literal absence from the new `String(err)`, including its
  class prefix; a different message still containing the literal stays weak.
- Existing: `crates/ripr/src/analysis/language/typescript/assertion_library_tests.rs`
  and the `tests/` modules beside it: `mock_form_tests.rs`,
  `scope_receiver_tests.rs`, `reexport_chain_tests.rs`.
- Existing: fixture `fixtures/typescript_tape_equal_oracle`.
- #8569: `crates/ripr/src/analysis/language/typescript/tests/guard_entry_tests.rs`
  and `guard_entry_guard.rs` unit tests pin the unentered-guard rule: an
  `exposed` non-predicate result whose changed line sits under an `if` /
  `else if` / `else` arm that every related test call provably leaves untaken
  reads `weakly_exposed`, and every unreadable shape (spread, defaulted or
  rebound parameter, helper or member call, file-level call, CRLF, deleted
  line) keeps the ladder verdict.
  A renamed default import can identify the owner in this check when export,
  module path and local binding resolve to that owner (#18256).
  For a single literal message edit in a final `throw new Error(...)`, a
  one-parameter function can also exclude the throw with a preceding
  `if (b !== 0) return b;`. When every related call supplies a numeric
  literal that takes that return, the finding is `reachable_unrevealed` with
  infection `no`. The adapter test `isolated_throw_message_after_a_nonzero_return`
  pairs this case with a zero input checking the message and a zero input
  checking only that an error is thrown.
  A first statement such as `if (b === 0) throw new Error("zero");`
  can also exclude a changed literal message (#11034). Every related call
  must supply numeric literals at all parameter positions and a nonzero
  value at the position for `b`. The condition still runs. Changing the
  condition itself withdraws this inference.
  The `crates/ripr/src/analysis/language/typescript/guard_entry_guard/tests.rs` unit tests (`reads_then_else_if_and_else_arms`,
  `comments_before_if_do_not_shift_the_condition_text`,
  `mock_module_loaders_and_call_result_chains_are_unreadable`,
  `indexed_and_parenthesized_receivers_are_not_readable`,
  `bracket_indexed_calls_are_unreadable`, `deeply_nested_conditions_give_up`
  and `nested_methods_and_comments_inside_conditions`) pin the reader, and
  `bracket_calls_and_loaders_keep_exposed` is the production-path negative
  for bracket-indexed calls and `jest.requireActual(..)` chains.
- #8569: the same rule reads a guard on a property destructured from an
  options-object parameter (`{ preserveOrder = true } = {}`) against the
  object-literal argument of every related test call: an omitted key or an
  explicit `undefined` applies the literal default, and a spread, computed
  key, accessor, method, duplicate key, shorthand or non-literal value, a
  non-object argument, an omitted argument without a `= {}` default, or a
  default that is not a literal keeps the ladder verdict.
  `reads_destructured_options_parameters`,
  `option_defaults_and_literal_objects_decide_the_guard` and
  `a_reassigned_or_shadowed_option_local_is_not_read` pin the reader, and
  `an_options_object_guard_no_test_input_enters_withdraws_exposed` and
  `an_options_object_guard_some_test_input_can_enter_keeps_exposed` are the
  production-path positive and negative.
- #8569: a braceless `if (c)` / `else if (c)` head that directly precedes the
  changed line makes that line the arm's one statement, read with the same
  rule. Any other text before the line (a loop head, a nested braceless `if`,
  a continued condition, an `else` after a braceless arm, or a second
  statement on the changed line, which the head does not guard) reads no
  extra condition and only withdraws exclusions.
  `braceless_arms_read_their_head_and_nothing_else` pins the reader, and
  `a_braceless_arm_no_test_input_enters_withdraws_exposed` and
  `a_braceless_arm_some_test_input_can_enter_keeps_exposed` are the
  production-path positive and negative.
- #17978: a first-level `if (c)` before the changed line whose arm always
  leaves the function is one more condition of the same rule, needed false: a
  call whose literal inputs make `c` hold returns or throws before the line.
  Only a plain `if` directly in the function body is read (`if (c) { ..;
  return x; }`, or the braceless `if (c) return x;`), and only when the last
  statement at the arm's own level is a `return` or `throw`. An `else if`
  arm, an arm that ends in a nested block or an object literal, a guard inside
  a loop or `try`, a changed line inside a nested function, and a changed line
  that declares a `function` (which is hoisted above the exit) read no
  condition, and a parameter the body rewrites is not the argument, so each
  keeps the verdict. The finding then says the line runs only past the early
  exit rather than naming an enclosing guard.
  `crates/ripr/tests/typescript_early_exit_before_change.rs` holds the
  production-path positives and negatives, with the fixtures
  `typescript_early_exit_taken_before_change` and
  `typescript_early_exit_passed_before_change`.
- #22434: the early-exit condition is read only when the diff replaces one
  line, because in a wider hunk the exit's own guard may be what changed and
  a call that leaves early on the new side may have reached the line on the
  old. A function the diff adds whole has no old side (the old module has no
  function it could have been, `OldOwner::Absent`), so there every changed
  line reads the early exits before it, whatever the hunk's width. A
  function that already existed keeps the one-line limit. The condition
  reader also no longer refuses a `?` inside a string literal
  (`s.includes("?")`) as if it were a ternary or optional chain.
  `crates/ripr/tests/typescript_new_function_early_exit.rs` holds the
  production-path positives and negatives, with the fixtures
  `typescript_new_function_early_exit_taken` and
  `typescript_new_function_early_exit_passed`.
- #8569: a line inside a lone `case <literal>:` clause of `switch (identifier)`
  reads `identifier === literal` when the clause above ends in `break`,
  `return`, `throw` or `continue`, so only dispatch can enter it. Stacked
  labels, `default`, a clause reachable by fall-through (including after a
  braced clause), a computed discriminant, a non-literal label, and a label on
  the changed line itself read no condition.
  `switch_clauses_read_a_lone_case_label_and_nothing_else` pins the reader,
  and `a_switch_clause_no_test_input_selects_withdraws_exposed` and
  `a_switch_clause_some_test_input_can_select_keeps_exposed` are the
  production-path positive and negative.
- #17978: the same rule reads two more guard operands from a literal
  argument. `p.length` is the length of a text literal argument made of ASCII
  characters, wherever the guard sits, as long as the body never rewrites
  `p`; for an array literal argument without a spread or a hole it is the
  element count, read only at a first-level guard that nothing but inert
  declarations precedes, because the body could grow or shrink the array
  before a later guard. The count is of elements, not commas: an element that
  holds a comma of its own (`new Map<string, number>()`, `/,/`, a comment, an
  escaped quote) is one element (#18637). A template literal holding a raw
  carriage return is not read as text, because JavaScript reads CRLF there as
  one character. An array, object or function literal argument is
  truthy, is never strictly equal to a primitive literal, and is never loosely
  equal to `null` or `undefined`; other loose comparisons coerce and stay
  unread. A non-literal argument or a rewritten parameter keeps the verdict.
  `crates/ripr/tests/typescript_argument_shape_guard.rs` holds the
  production-path positives and negatives, with the fixture pairs
  `typescript_text_length_guard_skipped_input` /
  `typescript_text_length_guard_entered_input` and
  `typescript_null_guard_object_argument` /
  `typescript_null_guard_null_argument`.
- #17978: the head of a first-level `for (const x of p)` (or `let x`) reads
  as the condition `p.length > 0` of the same rule, so an empty array literal
  argument leaves the loop body unrun. It is read where the array length is:
  for an array literal argument without a spread or a hole, at a first-level
  statement that nothing but inert declarations precedes. A destructured loop
  variable, `for await`, `for .. in`, a counted `for`, a computed iterable, a
  text argument, a rest parameter, a braceless loop and a nested loop read no
  condition. The finding names the
  loop head, not the derived length test.
  `a_for_of_head_over_one_identifier_reads_as_a_length_test` pins the reader,
  and `an_empty_array_argument_never_runs_a_for_of_body` and
  `a_for_of_body_some_call_may_run_keeps_credit` in
  `crates/ripr/tests/typescript_argument_shape_guard.rs` are the
  production-path positive and negatives, with the fixture pair
  `typescript_for_of_empty_array_argument` /
  `typescript_for_of_filled_array_argument`.
- #20152: two extensions of the same reader. An owner-call argument held in
  a test-body `const` reads as the literal it binds when the binding is one
  `const` declarator (an optional type annotation is allowed) whose
  initializer is an array or primitive literal, and the name is mentioned
  exactly once more in the test body (the call); a rebound, mutated or
  further-mentioned binding reads no value. And a braced `for...of` that is
  the one statement of a braceless first-level `if` needs both the `if`
  condition and the loop's `p.length > 0` test, read at the same first-level
  statement; any other statement after the `if` head reads no condition.
  `a_braced_loop_under_a_braceless_if_reads_both_conditions` pins the
  reader, with the fixture pairs
  `typescript_for_of_empty_const_argument` /
  `typescript_for_of_filled_const_argument` and
  `typescript_braceless_if_for_of_empty_argument` /
  `typescript_braceless_if_for_of_filled_argument`.
- #20152 string-method guard: the #8569 reader evaluates
  `name.startsWith("x")`, `name.endsWith("x")` and `name.includes("x")` when
  `name` holds a string literal for the call and the one argument is a string
  literal, so a guard such as `if (input.startsWith("data:"))` that no tested
  string passes reads `reachable_unrevealed`. A position argument, a
  non-literal needle or argument, `?.`, a chained or member receiver, a regex,
  a user function, a rewritten parameter and any condition holding `?` are not
  read and keep the verdict. Pinned by
  `a_string_test_on_a_literal_argument_is_read`,
  `a_string_test_on_a_rewritten_parameter_is_not_read` and
  `a_string_prefix_guard_is_read_against_the_tested_strings`; fixtures
  `typescript_string_prefix_guard_unentered` (honesty-corpus case) and
  `typescript_string_prefix_guard_entered`.
- #17978: the rule requires that the owner's module names the owner once and
  that every mention of it in a test is a call. An owner that shares its name
  with a property (`price(item)` typed `item: { price: number }` that returns
  `item.price`, called as `price({ price: 4 })`) used to fail both counts and
  keep `exposed`. A property key is not a use of the owner: the word directly
  after `{` or `,` and before `:`, inside braces written where a value or a
  type is expected. Neither is a plain member read off one of the owner's own
  parameters inside the owner, when the body never rewrites that parameter.
  A shorthand `{ price }`, a property value, a call through the member
  (`item.price()`), a longer chain, optional chaining, and every other
  mention still count, so recursion, a sibling that calls the owner and an
  owner passed along as a value keep the verdict.
  `only_object_keys_in_value_position_are_blanked` and
  `only_a_plain_member_read_off_a_parameter_is_blanked` pin the readers, and
  `an_owner_named_like_a_property_it_reads_is_still_read` and
  `another_use_of_a_property_named_owner_keeps_credit` are the
  production-path positive and negatives, with the fixture pair
  `typescript_property_named_owner_object_argument` /
  `typescript_property_named_owner_null_argument`.
- #17978: the same rule reads the call inputs the extractor already
  resolved. For an inline literal `it.each` / `test.each` table, written
  `root.each(<array of literal arrays>)(<string title>, <callback>)`, the
  callback body is read once per row with the row's literals in place of the
  callback's parameters, under the table rule's own refusals (a table
  variable, a non-literal cell, a row of another width, a destructured,
  rewritten or shadowed parameter); a registration with a third argument, a
  computed title or a nested receiver is not read. Every row must hold the
  same number of owner calls as the callback, and every one of them must
  leave the guard unmet. For a same-file assertion helper the extractor
  inlined (#9636), the test file is read as the extractor read it: each
  helper call replaced by the helper's assertions, and the helper
  declarations dropped only when no call of any helper remains. A helper
  call in a hook, under a condition or with a non-literal argument remains,
  so the declaration still names the owner outside the tests and the verdict
  is kept.
  `each_row_bodies_substitute_an_inline_literal_table_only` and
  `ts_helper_declarations_are_dropped_only_when_no_call_of_them_remains` pin
  the readers. `table_rows_that_all_leave_the_guard_unmet_are_not_credited`,
  `a_table_some_row_or_call_may_enter_keeps_credit`,
  `an_inlined_helper_call_that_leaves_the_guard_unmet_is_not_credited` and
  `a_helper_some_call_may_enter_through_keeps_credit` in
  `crates/ripr/tests/typescript_argument_shape_guard.rs` are the
  production-path positives and negatives, with the fixture pairs
  `typescript_each_rows_leave_guard_unmet` /
  `typescript_each_row_enters_guard` and
  `typescript_inlined_helper_leaves_guard_unmet` /
  `typescript_inlined_helper_enters_guard`.
- #18593: for a stable parameter bound to a plain string literal, `p[n]`
  reads one UTF-16 code unit at a nonnegative decimal index with no leading
  zeroes. The reader leaves an out-of-range index, a surrogate code unit,
  a computed index or an escaped string unknown. This reading requires a
  plain argument list of literals, parameters without defaults or destructuring,
  and no `arguments`, `eval`, `with` or escapes in the owner. Otherwise the
  original binding or its position can be uncertain. The CLI tests in
  `crates/ripr/tests/typescript_argument_shape_guard.rs` cover both arms of
  the decision and a test containing calls on both sides.
- #15261: the same rule reads `Array.isArray(p)` and a strict
  `typeof p === 'lit'` / `!==` (either operand order) on a stable parameter
  `p` against the literal argument of every related test call: primitives,
  an omitted argument (`undefined`), and whole array, object and
  arrow-function literals. Loose `==` / `!=` against `typeof`, a computed,
  indexed, cast or member-read argument, a defaulted or rebound parameter,
  and an owner that may shadow or replace `Array` (a parameter or local
  binding, a member write or `delete`) read no condition.
  `typeof_and_array_is_array_read_literal_argument_shapes` pins the reader,
  `array_is_array_and_typeof_guards_withdraw_exposed_for_other_inputs` is the
  production-path positive and negative, and the honesty-corpus fixtures
  `typescript_array_is_array_guard_skipped_input` and
  `typescript_typeof_guard_skipped_input` refuse promotion independently.
- #18263: the same rule reads a changed arm of a JSX ternary. When a
  single-line replacement edits one arm of one top-level `{p ? a : b}` (or
  `{!p ? a : b}`) in a `.tsx` / `.jsx` component whose only parameter is a
  destructured props object binding `p` by name with no default or rename,
  and the component names `p` nowhere else, a JSX element `<Owner .../>` is
  read as a call whose props object holds its literal attributes: an absent
  attribute is `undefined`, a bare `p` is `true`, `p="x"` and `p={literal}`
  are that literal. When every element of every related test leaves the arm
  untaken, the finding reads `reachable_unrevealed` with infection `no`.
  Each related test must relate by a direct, aliased or re-export-chain
  import of the owner, import nothing beyond the owner, the test runner and
  `@testing-library/*`, name the owner only as JSX tags inside its test
  bodies, and not mention `cloneElement`, `createElement`, `React`,
  `require` or `import`, since each can feed the component props this
  reader does not see. A spread attribute, a non-literal or repeated
  attribute, a defaulted, renamed or reused prop, a second parameter, an
  owner its module names twice (`defaultProps`, recursion) and any other
  shape keep the ladder verdict. The `jsx_prop_arm` unit tests pin the
  reader, `a_render_that_never_selects_the_changed_arm_withdraws_exposed`
  and `a_render_that_may_select_the_changed_arm_keeps_exposed` are the
  production-path positive and negatives, and the fixtures
  `typescript_jsx_untaken_ternary_arm` (`reachable_unrevealed`) and
  `typescript_jsx_selected_ternary_arm_exposed` (`exposed`,
  `must_stay_exposed`) pin the CLI reading with honesty-corpus cases.
- #15261: a braced entry guard of the form `if (typeof p.key === 'kind')`
  or `!==` can read a single own data property from a call such as
  `size({ kind: 7 })`. The owner has one stable, non-defaulted parameter.
  A string, number, boolean or null literal supplies its runtime kind.
  A missing, computed or spread property, a binding supplied as the argument,
  and a guard after another statement leave the existing verdict in place.
  `typescript_typeof_member_guard_skipped_input` exercises the CLI. The
  skipped, entering and unknown calls are pinned by
  `entry_typeof_member_credits_only_possible_calls`.
- #15261: for a single parameter without a default, the first braced
  `if (typeof p === 'kind')` or `!==` reads the type of an explicit literal
  primitive before assignments in the arm. A first declaration
  `const k = p && p.key;` followed immediately by `if (k === literal)`
  or `!==` reads the single literal own data property of an object argument.
  Earlier writes, dynamic values and other receivers provide no such evidence.
  `first_guard_reads_its_input_before_later_writes` exercises both forms.
- #15261: a braced first-level guard also reads after any number of inert
  declarations: `const`/`let` declarators whose value is a literal, an
  identifier, `p.key`, `p && p.key` or `{ key, key: local } = p`, with no new
  binding for a parameter name. At that guard every parameter still holds the
  call's argument, so the condition reads `p.key`, a local derived from it,
  `typeof` either and `Array.isArray` of either, against one explicit own data
  property of an object-literal argument (a primitive, array, object or
  arrow-function literal value). Any other statement before the guard (a
  write, a call, an `if`, a `var`), a destructured options parameter, a
  default that could run, a hoisted `function p`, and a missing, inherited,
  computed, spread, duplicated, accessor or `undefined` property leave the
  existing verdict in place.
  `first_level_guard_reads_members_and_derived_locals_after_inert_declarations`
  and `entry_member_guards_keep_exposed_when_anything_could_run_first` are the
  production-path positive and negative, and the honesty-corpus fixture
  `typescript_derived_member_guard_skipped_input` refuses promotion
  independently.
- #16435: a test registered through a renamed root
  (`import { test as t } from 'vitest'`) reads like its `test` spelling. The
  outer registration callee is read as `test`, since extraction already proved
  it is a known runner registration. A nested call through the alias inside the
  test is still an unread call and keeps the ladder verdict. Every owner
  reference in the masked test text must also be a call the reader parses
  (`owner_reference_count`); a call it cannot read, such as one with a comment
  before its `(`, keeps the ladder verdict instead of being dropped.
  `only_the_outer_registration_root_reads_as_test` and
  `owner_references_count_only_code_words` pin the reader, the fixture
  `typescript_vitest_renamed_root_unentered_guard` is the honesty-corpus case, and
  `a_renamed_registration_root_withdraws_exposed_like_its_test_spelling` and
  `a_renamed_registration_root_keeps_exposed_when_entered_or_unread` are the
  production-path positive and negative.
- #15261 follow-up: the #8569 reader also tolerates a test-file `const`
  outside every test body when its one-line initializer is a numeric literal,
  a quoted string without escapes, `true`, `false`, `null`, `{}` or `[]`
  (an optional plain type annotation allowed). A primitive constant cannot
  change what a test passes the owner; an empty `{}`/`[]` constant counts only
  when its declaration is the one place the file names it. A constant passed
  as an argument stays an unread input. `let`, several declarators, a template
  or call initializer, a missing `;`, trailing code or a comment, and a name
  shadowing `undefined`, `NaN`, `Infinity` or a runner call keep the existing
  verdict. The test file text and the owner module text for the recursion
  check are read from the analyzed snapshot (HEAD under a committed-history
  diff), the same text as the parsed bodies and owner. A test body
  that binds `undefined`, `NaN` or `Infinity` keeps the existing verdict,
  since an argument with that spelling is then a local value.
  `literal_test_file_constants_do_not_block_an_unentered_guard`,
  `test_file_constants_keep_exposed_when_entered_or_unread`,
  `a_body_binding_of_a_literal_name_keeps_exposed` and
  `the_constant_gate_reads_the_committed_test_file` and
  `the_recursion_check_reads_the_committed_owner` are the production-path
  positives and negatives, and the honesty-corpus fixture
  `typescript_guard_skipped_beside_test_constants` refuses promotion
  independently.
- #21149. A statement before a guard head may end at its line break
  instead of a semicolon. The reader starts the guard's segment at the last
  line that begins with `if`, `else`, `for`, `while` or `switch` when the
  text before that line is a complete statement: it ends in a name or a
  number that is not an open keyword (`else`, `typeof`, `in` and
  the like, unless it is a member name after `.`), in `]`, in a string or
  template, or in the `)` of a call. A line that ends in an operator, a
  comma, `=>`, a regex literal, a parenthesized expression or the head of
  another `if`, `for`, `while`, `with`, `switch` or `catch` leaves the
  segment whole, which reads no condition as before. Statements inside a
  `switch` clause still share a segment. A head directly under an `if (..)`
  or `else` line starts at that line. The earlier statements then count
  as code before the guard: each one that ends at its line break (the next
  line starts with a name) is read as a statement of its own, so an early
  `if (c) return` is counted as it is with a semicolon, a write to a guard
  input keeps the existing verdict, and a declaration whose binding, annotation or
  initializer spans a line break is refused, since the break may hide a
  second statement (`let n: Array<string>` then a write on the next line).
  A braced block's last statement is read after earlier ones that end at
  their line breaks, so its `return` is counted. `semicolon_free_statements_read_the_same_conditions`
  compares each guard source with its semicolon-free copy line by line,
  `a_line_break_that_leaves_a_statement_open_reads_nothing` holds the
  refusals, `a_guard_after_a_semicolon_free_statement_is_read` is the
  production-path positive with entered, computed and rebound controls, and
  the honesty-corpus fixture `typescript_guard_skipped_without_semicolons`
  refuses promotion independently.
- #21961. A line that ends in the bare keyword `return` ends its statement,
  since JavaScript allows no line break between `return` and its value. This
  holds whatever the next line starts with, including `(`, `[` or a
  template, and across a block comment that holds a line break. A member
  name (`a.return`) or a longer identifier is not the keyword. So
  `if (c) return` above a line that starts a control head is the same early
  exit as `if (c) return;`, and a braced arm that holds an own-level
  `return` among its last statements exits whatever text follows. Limit: a
  line that starts `try`, a labelled head (`out: if`) or a declaration that
  opens a brace (`const o = {`) is not split from the statement above it
  without a semicolon (after `return undefined` too), so that guard is not
  read and the verdict stands. `a_bare_return_ends_its_statement_at_the_line_break` holds the
  shapes, `a_guard_after_a_bare_return_is_read` is the production-path case
  with entered and sibling-test controls, and the honesty-corpus fixture
  `typescript_guard_skipped_after_bare_return` refuses promotion.
- #17972, #17777. A standalone `'use strict'` or `"use strict"` on the
  first nonblank line of the test file leaves the set of observed inputs
  unchanged. Without a semicolon, the next line of code must start with
  `const `, `let `, `var ` or `import ` so it cannot continue the string expression.
  Check the original file before removing imports or test bodies. Other
  expressions and calls outside the tests keep the existing restrictions.
  The CommonJS JSON.parse fixtures pair a valid input that skips the
  changed catch arm with an invalid input that exercises it.
- #17977, #17972: the #8569 reader, the rounding-mode reader and the boundary-input
  miss read CommonJS spellings like their ES-module twins. In the test file, an
  unindented one-line `(const|let|var) name = require('<literal>')`,
  `(const|let|var) { a, b: c } = require('<literal>')` or
  `(const|let|var) name = require('<literal>').member` whose every local is a binding
  the import reader recorded from that module is dropped like an `import`
  statement; its bindings are then judged as imports (owner module, test
  framework, or keep the verdict). A `let`/`var` the file writes again is no
  recorded binding, so it keeps the existing verdict. An indented or multi-line binding,
  a computed or template path, a computed member read, a call off the member or
  a `.default` read, a destructuring of a member read, a
  default in the pattern, a second statement or a comment on the line, and a
  file that rebinds `require` keep the existing verdict, as does any other
  `require(` outside the test bodies. In the owner module, the owner-named-once
  count skips an unindented one-line statement that only exports the owner
  under its own name: `module.exports = { a, price }` (shorthand members
  only), `module.exports = price`, `exports.price = price`,
  `module.exports.price = price`, `export { a, price }` and
  `export default price`. A renamed member, a wrapped value, a sibling that
  calls the owner and a re-export with `from` still count as a second use.
  `crates/ripr/tests/javascript_commonjs_untaken_branch.rs` holds the
  production-path positives and negatives, and the honesty-corpus fixtures
  `javascript_commonjs_untaken_branch` (must not promote) and
  `javascript_commonjs_entered_branch` (must stay `exposed`) refuse a
  re-blessed promotion or demotion independently.
- #15306: a changed one-line `return <literal>` whose owner returns only
  distinct scalar literals (a switch or if-chain lookup) is credited only when
  some strong related assertion expects the arm's old or new literal (either
  distinguishes the versions when the call takes the arm). When another arm
  also returns the new literal, an exact assertion expecting it counts as that
  arm's result only when its call's literal inputs provably leave the changed
  arm closed (the #8569 condition reader) and the owner's module names it
  once (no recursion or re-export); otherwise it keeps the verdict. The rule
  applies only to a lone one-for-one line replacement in the file. The changed
  line is located, and its selector read, from the owner text's own first
  line (an arrow after `export const dir =` starts one line later), and the
  text must hold the changed line there. Argument slots skip commas inside comments; an unterminated comment
  or string leaves them unreadable. A `return undefined` with an `undefined`
  binding in scope is refused, and a BigInt literal (`5n !== 5`) is an
  unreadable return. A catch parameter that binds `undefined` is in scope only
  inside its own clause: an explicit `return undefined` there is an unreadable
  return, while a bare `return;` there and a `return undefined` after the
  clause read the global
  (`a_catch_bound_undefined_does_not_credit_another_arm`).
  When every strong assertion on a direct owner call expects another arm's
  readable literal, the change is not observed: the existing literal-return reading makes it
  `infection_unknown`, with a line naming the unpinned arm result.
  A changed multi-line return, a generator
  or concise-arrow owner, a non-direct relation, and a snapshot, structural,
  dynamic or table-row expected side on a direct owner call, and any strong
  assertion whose expected text spells the old or new literal (alone or inside an
  object, array or expression), keep the verdict.
  `tests/literal_arm_return_tests.rs` pins the reader
  (`a_switch_arm_literal_return_is_located_with_its_old_value` and its
  refusals) and the production path:
  `an_arm_no_assertion_expects_is_not_exposed_and_names_the_arm`,
  `an_assertion_expecting_the_arms_old_result_keeps_exposed`,
  `an_assertion_expecting_the_arms_new_result_keeps_exposed`,
  `a_shared_new_result_is_credited_only_on_the_selected_arm`,
  `a_recursive_owner_keeps_a_shared_new_result`,
  `a_reentrant_owner_keeps_the_verdict_for_a_shared_new_result`,
  `an_arrow_owner_whose_text_starts_on_a_later_line_locates_the_return`,
  `an_arrow_on_the_next_line_locates_the_changed_return`,
  `a_multiline_arrow_reads_the_changed_arms_own_selector`,
  `a_source_that_starts_after_the_owner_line_or_binds_undefined_is_refused`,
  `a_bigint_return_is_not_a_readable_scalar`,
  `an_unreadable_expected_side_keeps_the_verdict`.
- #21823: the #15306 rule also applies when another return is computed,
  unreadable or repeats the old literal, and when the changed return becomes
  `undefined`. An exact assertion on a whole owner call that expects a
  readable value equal to neither literal came back through another return. An
  object or array literal on the expected side of an exact matcher is such a
  value. The changed result can still come back into the call, or reach an
  assertion, another way, so this rule and the #15306 one both need three
  proofs. First, the owner can't run itself again: its module names it once
  beside plain exports, and a function expression's own name is not used.
  Second, every mention of the owner in the test files is an import or a call
  whose whole result a strong assertion reads, or one only checked to throw
  (`expect(() => dir(3)).toThrow()`). A second call held in a local or a hook,
  a helper or callback, an expected side built from the owner and a check rated
  below strong (`toBeNull()`, `toBeLessThan(0)`) each keep the verdict. Third,
  nothing else can bring a test to the owner. Every scanned source file that
  names the owner's module, or names a file that does, is marked, by a resolved
  specifier or by the last segment of a path it spells
  (`new URL('../src/b.ts', ..)`). So is a file that loads something this reader
  can't place: a path alias, an unlisted package, one of the workspace's own
  packages, a missing file, a computed specifier, a glob or a child process. A
  file that only re-exports passes on the names it re-exports. The verdict stays
  when a mark reaches the owner's own module, a test, a setup file or a
  configuration that names one, other than by the calls already read, and when
  the scan is incomplete. A loose `==` check against a value of another type
  keeps it too. Class and object-literal methods, multi-line returns, `as const`
  and a trailing comment are out of scope and keep the verdict. A re-export
  relation counts as a direct call here. Pinned by
  `an_arm_beside_a_shared_or_computed_return_is_located_as_not_sole`,
  `an_arm_beside_a_repeated_or_computed_return_needs_its_own_assertion`,
  `an_early_exit_is_credited_only_by_an_assertion_that_can_return_through_it`,
  `an_early_exit_is_kept_when_another_test_file_can_load_the_owner`,
  `an_exit_is_kept_when_a_test_may_reach_the_owner_by_an_unread_path`,
  `a_literal_only_owner_keeps_an_exit_a_weaker_check_sees`
  and `a_recursive_owner_keeps_an_exit_its_own_calls_reach`, and by the
  honesty-corpus fixtures `typescript_early_exit_other_result` (must not
  promote) and `typescript_early_exit_own_result` (must stay `exposed`).
- #18936: a one-line `return <expression>` replaced by a one-line
  `return <scalar literal>` at the function level of a plain function or
  arrow owner is not observed when every assertion of every oracle-eligible
  related test is an exact check that a whole owner call equals that literal
  (object-row and `each` rows are read per row; a barrel that re-exports the
  owner under its own name is the owner's own call). The edited statement yields
  the literal for any input, so an assertion that held on the replaced
  expression holds on the literal whichever return its call takes: the
  finding reads `weakly_exposed` and names the literal. No discriminator is
  named and no repair packet is ready: the changed line's own discriminator
  (`return value == true`) is what every assertion already checks.
  A rule that names the exact input to add (a collapsed conditional, a
  dropped operand, an arm no test enters) keeps its own finding text, and the repair packet stays
  not ready.

  The reading takes an unchanged related test to have held before the edit.
  This was decided on 2026-12-24 for PR #19473: a static check never runs
  either version, RIPR-SPEC-0238 (a `match` pattern neither message meets)
  and rule 20 here already read an unchanged test that way, and an `exposed`
  that rests only on a test already failing would send a reader away from
  the missing input. The assumption can only withdraw credit, the finding
  line states it, and no repair packet follows from it. A related test in a
  file the diff also changes may be new or re-expected and keeps the
  verdict. A test committed red before the edit that turns green on the
  literal reads `weakly_exposed` although it does tell the versions apart;
  an old expression that throws for the tested input is one such case.

  The rule applies only to a lone one-for-one line replacement in the file.
  These keep the verdict:
  - a literal that replaced a literal (the #15306 reading), `undefined` or a
    BigInt;
  - an old expression that reads none of the owner's parameters: a constant
    that differs from the literal gave every call another value, so an
    assertion expecting the literal failed before the edit and tells the
    versions apart (`return NaN;` to `return 0;`);
  - a nested callback's return, a method, generator or concise-arrow owner,
    and an owner its module names a second time in code (recursion, alias,
    wrapper; comments and literals are not code);
  - a mention of the owner in a related test's file other than its import
    and one call inside each judged assertion's observed argument: a hook, a
    helper, a local bound to the call, an alias, a callback argument, a
    nested call, a second call on the line, a registration not read as a
    test;
  - an owner that is its module's default export (a test may import it under
    any name);
  - any other TypeScript or JavaScript source ripr reads that spells the
    owner's name, a string or comment included, outside an `export { owner }
    from` list that keeps the name and the path of that list or of an
    `export * from` (`./isPromise.js`): a wrapper a test may reach the owner
    through, a helper, a test ripr did not relate;
  - a source that loads a path ripr does not read (a pruned directory such as
    `build`, a generated file), behind an alias or not: a wrapper may sit there;
  - a workspace with a `.vue`, `.svelte` or `.astro` file, or one whose
    sources were not all read, a configured `excluded_file_patterns` included;
  - a replaced expression that may do more than compute its value. It may
    hold names, literals, member reads, operators, `.test(...)` on a regex
    literal or on a module `const` regex without `g` or `y`, the methods
    `startsWith`, `endsWith`, `includes`, `indexOf`, `has`, `trim`,
    `toLowerCase`, `toUpperCase`, `slice` and `charAt`, the global calls
    `Array.isArray`, `Number.isInteger`, `Number.isNaN`, `Number.isFinite`,
    `Object.keys`, `Object.getPrototypeOf` and
    `Object.prototype.toString.call`, and a call of a function whose body
    holds nothing else. That function must be declared once in the owner's
    module, or be a named import (under its own name) from one workspace
    source the diff leaves alone; its body may hold only `const` locals, `if`
    and `return`, and its own calls are followed the same way. A package
    function, a re-exported, renamed, default, `async`, generator, reassigned
    or recursive one, a default or rest parameter, a `throw` or a write
    refuses, as does a module that rebinds the global;
  - a related test's file whose code holds `try`, `catch`, `fail`,
    `fails`, `failing`, `expectFailure`, `resolves`, `rejects` or `extend`: a caught
    or expected failure passes when the comparison fails, and a promise
    modifier rejects a plain literal;
  - a related test's file that uses a mock, spy, stub, call count, proxy or
    coercion hook, replaces one of those global calls, spells `prototype`
    other than in `Local.prototype.constructor = ..` for a class or function
    the file declares or `Object.setPrototypeOf(local, ..)` for a `const`
    object literal, defines a getter or its own version of one of
    those methods, spells a `\u` escape, loads a module outside its
    import lines (`importActual` included), or uses a namespace object other than as `S.member`;
  - a workspace file that supplies a name the related test's file imports,
    through any re-export and with that file's own imports, when it does the
    same: an exported object whose getter counts its reads lets a second check
    notice the edit. Such a file may spell `prototype` and call `.valueOf()`,
    but not write to a prototype. A file that is missing, does not parse,
    computes the path of a module it loads, or is the 257th read refuses too, and
    so does one the diff also edits, other than the owner's own: nothing says
    the test held before the edit. Any file loaded along the way counts too
    when it runs code while it loads; a file a barrel only happens to export
    as well does not count otherwise. Neither a package nor a setup file named
    in the runner's configuration is read;
  - a non-direct relation, a truthiness or other non-exact assertion, a
    negated, dynamic, mock or error expected side, a member or transform of
    the result, and any assertion expecting another value (`0` and `-0` are
    different values).

  An assertion that does not name the owner is not judged: the file names the
  owner only in the judged checks and the replaced expression has no effect,
  so nothing else in the test can see the edit (is-what's `Basic true tests`
  checks many functions in one test).

  The same reading covers a returned condition changed in one clause. The old
  result is taken as given: a `true` conjunction had only truthy clauses, a
  `false` disjunction only falsy ones. When those values alone settle the new
  condition at the same boolean, an assertion expecting that boolean cannot
  tell the versions apart: `a && b` to `a || b` or `a && true`, and `n > 0` to
  `n >= 0`, keep every `true`. Both conditions must only read, the result must
  be `true` or `false` itself (a called function must return nothing else),
  and a clause the old result does not settle refuses. So does a return inside
  the block of a `try`: the old condition may have thrown for a tested input,
  and the `catch` returned the expected boolean (#21989). It does not refuse
  when every judged call passes a string literal and the old expression cannot
  throw for a string: the `catch` never ran. A return changed to a literal
  gives the value the `catch` returned, and is judged as outside a `try`; a
  test that checks what else the `catch` did is a known miss. An edit that settles
  both results, or only reorders or regroups the clauses, changes nothing and
  keeps its reading, and so does a line any other rule already speaks about.
  So does an edit whose two results are already worked out at a checked input
  (`qty >= 10` to `qty > 10` with `price(10)` expecting `false`): that check
  fails on the old code, so the assumption does not hold for it.

  Known limits: a source that reaches the owner without spelling its name (a
  computed key, `Object.values` of the module in another file), a getter or
  a custom object that a test imports from another file, a stand-in method
  installed by a logical or destructuring assignment (`o.has ??= ..`), a caller named only
  in markdown, HTML or JSON, an import alias that maps to a pruned or
  generated file without spelling it, and a test inside a pruned directory
  are not seen.
  `tests/returned_literal_pin_tests.rs` pins the reader
  (`a_return_replaced_by_a_literal_is_located` and its refusals) and the
  production path: `a_literal_every_row_already_expects_is_not_exposed`,
  `hand_written_assertions_that_all_expect_the_literal_are_not_exposed`,
  `a_barrel_import_of_the_owner_reads_the_same_way`,
  `a_row_expecting_another_result_keeps_exposed`,
  `an_assertion_the_reader_cannot_equate_keeps_the_verdict`,
  `a_constant_replaced_by_the_expected_literal_keeps_exposed`,
  `a_related_test_the_diff_changes_is_left_to_running_both_versions`,
  `an_owner_call_outside_the_related_tests_keeps_exposed`,
  `an_owner_mention_outside_the_judged_checks_keeps_the_verdict`,
  `a_caught_expected_or_promised_check_keeps_the_verdict`,
  `an_unchanged_test_is_taken_to_hold_before_the_edit`,
  `another_source_that_names_the_owner_keeps_exposed_when_a_test_may_run_it`,
  `a_related_file_that_can_see_past_the_checks_keeps_the_verdict`,
  `an_old_expression_that_may_do_more_than_read_is_refused`,
  `a_stateful_or_unknown_module_regex_keeps_exposed`,
  `an_owner_a_test_may_know_by_another_name_keeps_the_verdict`,
  `a_check_and_an_import_over_several_lines_are_read`,
  `a_rule_that_names_the_input_keeps_its_text`,
  `an_owner_named_again_in_its_module_keeps_exposed`,
  `a_string_literal_every_assertion_expects_is_not_exposed`,
  `a_call_that_only_reads_and_checks_of_other_functions_are_read`,
  `a_call_that_may_do_more_than_read_keeps_exposed`,
  `a_called_function_the_diff_changes_keeps_exposed`,
  `a_test_file_that_may_watch_the_call_keeps_exposed`,
  `an_imported_file_that_may_record_the_read_keeps_exposed`,
  `an_imported_file_the_diff_also_edits_keeps_exposed`,
  `a_clause_that_gives_no_boolean_or_runs_a_hook_keeps_exposed`,
  `code_that_runs_while_a_helper_loads_keeps_exposed`,
  `a_module_named_after_its_export_is_read_through_the_barrel`,
  `an_edited_clause_settles_the_result_it_cannot_change`,
  `a_relaxed_clause_no_check_can_tell_is_not_exposed` and
  `a_relaxed_clause_a_check_may_tell_keeps_its_verdict`. Not covered:
  an edit whose result needs the value of a tested input (a clause edit when
  the checks expect both results, a changed `join` separator no tested input
  contains twice) keeps its existing reading.
- #15393: an edit that changes only one default parameter value of the owner
  (on a one-line signature or its own parameter line) is not observed when
  every call of every direct, aliased or barrel-followed related test passes
  a value at that position that cannot be `undefined` (a literal, object,
  array, function, template or whole `new` expression, under any trailing
  `as T`, `satisfies T` or `!` cast). Every owner call elsewhere in a related
  test file, and in the owner's own module (its own body included), must fill
  the position the same way, and no other workspace file may name the owner
  outside a pure re-export. It reads `reachable_unrevealed` with infection
  `no` (`default_not_applied`), naming the parameter and the observed calls.
  The verdict stands on: an omitted argument; `undefined`, an identifier or a
  spread argument; a relation through a wrapper or entry; another caller; a
  default export or renaming re-export; an import that renames a binding or
  has code after it on its line; a namespace import, `require`, dynamic
  `import()`, `requireActual` or `importActual` of the owner's module or
  of a barrel that re-exports it (its file stem, or its directory for an
  `index` file) in another file; an import or re-export line with code after
  its specifier; a loader or computed
  key; an owner reference whose call arguments the reader cannot parse (a
  comment before the parenthesis, an unbalanced argument); and a truncated
  scan or a skipped symlink. The advice asks for a test call that omits the
  argument.
  #21843: a default on one side only (`ms: number` to `ms = 1000`, or back) is
  the same edit, since a call that passes the argument never reads it. The
  finding says whether the default is moved, added or removed. For a removed
  default it asks for an omitting call only if a caller may still omit the
  argument. The parameter's
  type and `?` may change with it. A call that omits the argument keeps the
  verdict; the #14817 reading below stays limited to a moved default (#21892).
  Honesty corpus case `typescript_vitest_unused_added_default`.
  Scope limit: the scan reads the TypeScript adapter's default handwritten
  workspace files and ignores configured handwritten overrides, so callers
  in pruned build directories, generated or minified files,
  non-TS sources (`.vue`, `.svelte`, `.mdx`) or outside the workspace root
  are not seen. `tests/unused_default_tests.rs` pins the reader
  (`only_a_lone_default_value_edit_is_located`,
  `only_arguments_that_cannot_be_undefined_fill_a_default`) and the
  production path (`a_default_every_call_fills_is_not_exposed`,
  `a_call_that_may_use_the_default_keeps_the_verdict`,
  `a_call_the_argument_reader_drops_keeps_the_verdict`,
  `a_caller_the_scan_cannot_resolve_keeps_the_verdict`,
  `a_describe_titled_with_the_owner_name_is_not_a_caller`,
  `a_multi_line_import_is_not_a_caller_but_a_renaming_one_refuses`,
  `a_barrel_import_under_the_owner_name_is_followed`,
  `code_after_an_import_and_a_namespace_import_keep_the_verdict`); the
  honesty corpus case `typescript_vitest_unused_default_parameter` rejects
  promotion independently.
  #16970: an ordinary class method reads the same way. Its calls go through
  a receiver (`c.inc(1)`, `this.inc()`), so every member call of the method's
  name, on any receiver, in the related tests, the related test files and
  the owner's module counts as a call whose arguments must fill the
  position; a reference that is not a call (`arr.map(c.inc)`,
  `c.inc.call(c)`, `c.inc?.()`) keeps the verdict, as does any other
  workspace file naming the method. A string literal that is exactly the
  owner's name (`this['inc']()`, `this[ 'inc' ]()`, `const { 'inc': f } = c`,
  `const k = 'inc'; c[k]()`) in a related test body, a related test file or
  the owner's module keeps the verdict, for functions and methods alike
  (#17019); a test or suite title (`describe('pick', ...)`) is not a key.
  The related-test part of this refusal sits in the call intake both default
  rules share, so it keeps #14817's `default_applied` reading off as well;
  method calls are read only by this rule, not by `default_applied`.
  In a related test, each method call's receiver must be the class
  (`Counter.inc(1)`), a fresh `new Counter(...)`,
  or a local declared once as exactly `new Counter(...)` whose every other
  mention reads a member or is `expect(c)`; any other receiver
  (`[new Cursor()].at(0)` calls `Array.at`; a reassigned, destructured,
  chained or factory-built local; a shadowing callback parameter) keeps the
  verdict, since its filled call is no witness for the owner. Every mention
  of the class name in the test body must construct it, read a static
  member (`Counter.x`, `Counter?.x`) or annotate a typed declaration;
  otherwise the class may be shadowed and the verdict stays (a renaming
  import in a related test file already refuses the rule). Block scope and monkey-patching
  (`c.inc = vi.fn()`) are not modeled. A call whose argument text holds `<` or `>` keeps the verdict,
  since the text argument reader splits type arguments at their comma
  (`new Map<string, number>()`) and would misplace the changed position. A method whose
  class has an `extends` clause (or whose class declaration is not found)
  keeps the verdict, since a base class, often a library's, may call it
  where no workspace file names it, and so does a method the runtime calls
  implicitly (`toString`, `valueOf`, `toJSON`, `then`, `toLocaleString`,
  `handleEvent`, the iterator protocol's `next`, `return`, `throw`, and the
  stream source, sink and transformer hooks `start`, `pull`, `cancel`,
  `write`, `close`, `abort`, `transform`, `flush`).
  An owner module the workspace scan skipped, or one that is also a related
  test file, keeps the verdict. Getters, setters, constructors and
  replaced methods are not read. `a_method_default_every_call_fills_is_not_exposed`
  pins the production path with its omitted and `undefined` controls;
  `a_method_caller_the_scan_cannot_resolve_keeps_the_verdict` pins a bare
  reference, an omitting or computed `this` call, an `extends` clause, an
  implicitly called name, an omitting optional-chain
  call, another file naming the method and an omitting static call, and
  `a_filled_optional_or_static_method_call_is_not_exposed` the filled
  optional-chain and static calls; the
  honesty corpus case `typescript_vitest_unused_method_default` rejects
  promotion independently.
  A one-line arrow bound to a name (`export const wait = (s, ms = 500) =>
  s + ms;`) is read the same way (#22131): its recorded source is the arrow
  alone, so the text before and after it on the file line (`export const
  wait = `, the `;`) must be the same on both versions and is cut from the old
  line before the parameters are compared.
  `a_one_line_arrow_default_every_call_fills_is_not_exposed` pins it with an
  omitting control.
- #23496: an edit that changes only the default of one field an argument is
  destructured into (`{ size = 'lg', label }` in the parameter list, or
  `const { size = 'lg' } = options;` as the body's first statement), on one
  line or several, is not observed when every call the related tests make
  passes an object literal whose value for that field cannot be `undefined`.
  The finding is `weakly_exposed` and asks for a call that omits the field. A
  spread, a computed key, a shorthand, a variable, or a test that may call the
  owner in a way this reader does not see keeps the verdict. So does another call in
  the owner's file or in the test file, `const z = () => f({ label: 'b' })`,
  that may leave the field out: a test can reach the default through it.
- #14817: the converse of #15393. When the edit changes only one default
  parameter value of the owner and every call of every direct, imported, aliased
  or barrel-followed related test omits that argument (no argument reaches its
  position), no argument of any such call is a spread, and every supplied
  argument evaluates without running code (a literal, plain identifier,
  negated number, function value, or array or object literal of those;
  `f(boom())`, a member read or `new` never establishes that `f` runs;
  type assertions and parentheses are looked through, and an identifier
  read in its temporal dead zone is not modelled), and every earlier
  parameter binds a plain identifier with no default or a default of that
  kind that reads no binding when evaluated (a destructured earlier
  parameter, an earlier `a = boom()`, or an earlier `a = b` read before
  `b` is bound may throw before the changed default is read), the new
  default
  applies on each call read: infection reads `yes`
  (`default_applied`) instead of `infection_unknown` (`default_parameter`).
  The class stays as the ladder read it; no value is evaluated, so an exact
  assertion is not credited as discriminating the old and new default. A
  call that passes the position (including `undefined` or an identifier),
  any spread argument, a mix of omitting and passing calls, or any related
  call the reader cannot place keeps `infection_unknown`. Calls are read
  under every local the test binds to the owner, so `f(2); g(2, 3)` with
  `import { f, f as g }` is a mixed test, and any other import of the owner
  that the test body mentions but that was not read as a call name (such as
  `g (2, 3)` with a space before the paren) refuses both rules, as does a
  mentioned import from another workspace module that resolves through a
  relative path or the alias map (a renaming re-export or
  `export const g = f` can reach the owner) and a string subscript
  of the owner's name (`m [ 'f' ]` followed by a call). A namespace receiver of the
  owner's module (static, dynamic-import, default-object or barrel) may
  appear only as `lib.f` or `lib?.f`; any other use, such as
  `lib.default(2, 3)` for a default-exported owner, refuses both rules.
  Requiring every read call to omit is stricter than infection needs: one
  observed call that omits the argument already applies the new default.
  An imported name that the owner's own module binds to the owner (an
  `f as multiply` specifier of any `export { ... }` clause, grouped, split
  or across lines; `h = f`; `export default f`) and any `require(` or
  `import(` in the test body refuse as well; another export of that module
  (`add`) does not. Only these spellings are recognised (a typed
  `const h: T = f`, a wrapper or `module.exports` alias is not). An owner
  module whose code holds a unicode escape refuses any such unread import,
  and a unicode escape in the test body's code (not in a string or
  template text) refuses as well. This rule reads the test body
  only, with no workspace scan, so a filling call it cannot see (an
  unresolved package-style import that re-exports the owner, or a helper
  outside the test body) can leave a mixed test credited; that is still a
  true infection reading, because the omitting call it read applies the
  new default. #15393's `default_not_applied`, which needs every caller to
  fill, keeps its whole-workspace scan for those routes.
  Because the text argument reader
  can mistake a division for a regex or mispair a nested template, a related
  call with any `/` or backtick in its arguments refuses both default rules
  (this one and #15393) rather than risk a shifted argument position.
  `crates/ripr/tests/typescript_default_applied.rs` pins the omitting call,
  the bare call, the filled call, the ambiguous-argument controls, and the
  division, non-null, nested-template, second-import-name, other-route and
  namespace-default controls.
- #20530: the reading of a default edit does not depend on how the owner's
  lines are broken. `f(n = 3) { return n * 2; }` holds the body on the
  signature line, so an edit to the default alone read as a changed return and
  an exact assertion earned `exposed` whether or not a call applied the
  default. An edit that differs only in one default value on the owner's first
  line of an owner whose body is one returned expression is now read as the
  signature edit it is, on one line or several. A one-line body with more
  statements keeps the reading of its line.
  `default_applied` covers an ordinary class method called on its class, on
  `new Class(...)` or on a local bound once to it, under the receiver checks of
  #15393. The value witness (#17065) reads an owner whose body is one returned
  expression in any layout, including an expression-bodied arrow, and refuses
  an `async` or generator owner and an expression it cannot evaluate, such as
  one that reads `this`. Without the witness an applied default stays
  `weakly_exposed`. A receiver the reader cannot place, such as one assigned in
  `beforeEach`, keeps `infection_unknown`.
  `crates/ripr/tests/typescript_default_applied.rs::a_method_default_reads_the_same_on_one_line_and_on_three`
  pins both layouts for nine tests, and
  `a_method_default_is_not_credited_through_another_receiver` pins another
  class's method, a replaced member, an `async` method and a generator.
- Planned: one unit test per changed example (5, 6, 7, 8, 13, 14, 16, 18,
  19, 22, 23, 24, 31, 32, 33, 34, 35), and a verdict corpus holding all
  35 examples, each with
  the asserted parsed subject (registered test, collected assertion,
  relation) checked before the class.

- #9434 (rule 16): `crates/ripr/src/analysis/language/typescript/tests/playwright_unit_tests.rs`
  pins example 36. Corpus row `pw-step-heavy-parcel-threshold` moves from
  `gap` to `credited`; `pw-expect-soft-second-term`,
  `pw-tothrow-anchored-regex` and `pw-loop-registered-rounding-mode` keep
  their `known_false` entries under #9651, #9652 and #9653.

- #9685 (decision 20): `tests/rethrow_catch_tests.rs` pins the rethrowing
  handler against nine swallowing or replacing handlers, and
  `rethrow_wrapper.rs` unit tests pin the wrapper shape and every call form it
  refuses. Corpus rows `ts-trap-rethrown-assert` and `ts-trap-wrapped-through`
  move from `gap` to `credited`; `ts-trap-swallowed-assert` and
  `ts-trap-wrapped-swallow` stay `gap`.

- #16969 (dropped boolean operand):
  `crates/ripr/src/analysis/language/typescript/tests/dropped_operand_tests.rs`
  pins the operand reader (both directions, chain positions, literal and
  precedence refusals) and the expression-bodied arrow reader;
  `crates/ripr/tests/typescript_dropped_boolean_operand.rs` runs `ripr check`
  on the issue shape (dropped and added, `weakly_exposed`), and on a dropped
  conjunct (a `return` and a one-line arrow owner) and a dropped disjunct, each
  `exposed` under a deciding literal input and `weakly_exposed` under an
  undeciding twin. Fixtures `typescript_vitest_dropped_conjunct_undecided` and
  `typescript_vitest_dropped_conjunct_deciding` pin the production `check`
  output and are RIPR-SPEC-0108 honesty-corpus cases.

- #13726 (collapsed condition):
  `crates/ripr/src/analysis/language/typescript/tests/dropped_operand_tests.rs`
  pins the condition reader (both directions, conditional, `if`, `while`,
  `!` and boolean-position `&&` / `||` operands, and the argument,
  assignment, return, comparison, tighter-operator, literal, string and
  value-position `&&` / `||` and side-effecting-condition refusals);
  `crates/ripr/tests/typescript_collapsed_condition.rs` runs `ripr check` on
  the ufo shape on a side-effect seam (`weakly_exposed`, naming the condition,
  beside a non-collapsed control that stays `exposed`) and on a returned
  conditional that reads `exposed` under a deciding literal input and
  `weakly_exposed` under an undeciding twin, and keeps `exposed` for
  value-position `name || fallback.label` and `user && user.name` edits and
  for a `++count ? ...` condition collapsed to `true`.

- #13750 (residual second bindings):
  `crates/ripr/src/analysis/language/typescript/tests/default_object_member_tests.rs::a_second_binding_the_resolver_cannot_place_withholds_beside_credited_controls`
  pins `@/`, `~` and `#` aliases, package-shaped specifiers naming the owner's
  module, an unresolved package import of a sibling name, and non-literal,
  concatenated and template loads as withheld, beside unrelated package and
  literal-load controls that stay `exposed`.

- #12459 (added guard):
  `crates/ripr/tests/typescript_added_guard.rs` runs `ripr check` on 22
  credited guards and 40 withheld ones, one owner and one test each. The
  withheld rows are tests that pass on both versions, fail on both, would pass
  with the guard deleted, or state no exact value;
  `fixtures/typescript_string_prefix_guard_entered` and
  `fixtures/typescript_added_string_guard_same_old_result` pin the rendered
  credited and withheld findings, both in the evidence-promotion-honesty
  corpus.

- #17417 (added input-conditional alternative):
  `crates/ripr/src/analysis/language/typescript/added_alternative_guard_tests.rs`
  pins the reader (appended, leading and middle elements, literal regex,
  character-class and string replace patterns, the unreadable pattern, and
  the returned, mapped, non-literal, dropped, non-replace and `||` refusals);
  `crates/ripr/tests/typescript_added_alternative.rs` runs `ripr check` on the
  issue shapes (an added search element and an appended replace), each
  `weakly_exposed` and not packet-ready with no activating input and `exposed`
  with an activating literal, and on a table test whose rows do and do not
  hold the added text. Fixtures
  `typescript_vitest_added_search_element_unactivated`,
  `typescript_vitest_appended_replace_unactivated` and the controls
  `typescript_vitest_added_search_element_activated_control` and
  `typescript_vitest_prepended_index_search_shift` (#18678: a leading element
  in an `indexOf` search keeps `exposed` under an exact index assertion) pin
  the production `check` output and are RIPR-SPEC-0108 honesty-corpus cases.
  The #17589 unit rows pin the case-direction value search, the loose-equality
  refusal and the exact-only replace-chain activating set;
  `widened_activating_inputs_match_the_review_matrix` in
  `crates/ripr/tests/typescript_added_alternative.rs` runs `ripr check` on 45
  review rows, each checked in node: inputs that change the result through a
  step the rule reads exactly stay `exposed`, inputs that leave it unchanged
  (function and `$` replacements, a joined needle, a case change in the wrong
  direction, an unreadable pattern or base, a later step that removes the
  written needle, a sticky pattern on a non-start match, a substring of a folded
  search value) stay `weakly_exposed`, and `join-a-b` is `exposed` through the
  exact deletion-join widening above, beside its `a-xb` and
  non-empty-replacement survivors. The #19614 rows
  credit a constant arrow replacement, a `(s + ";")` base, `\d+` and one-atom
  `+` patterns, a readable `$1` capture write, a sticky start match and a
  negative `fromIndex` shift onto the appended element, beside survivors whose
  input the earlier step does not write the needle for.
  `widened_needles_bind_to_the_chain_base_parameter` pins the same widened
  texts in a second owner argument at `weakly_exposed` and in the chain's base
  argument at `exposed`. The `must_not_promote` cases
  `typescript_vitest_replace_chain_written_unactivated` and
  `typescript_vitest_case_folded_search_unactivated` and the `must_promote`
  controls
  `typescript_vitest_appended_replace_chain_written_control`,
  `typescript_vitest_reverse_prefix_predicate_control` and
  `typescript_vitest_loose_equality_predicate_control` keep `exposed` where a
  tested input changes the result without holding the added text.

- #21887 (rule 9c, un-awaited `async` owner):
  `crates/ripr/src/analysis/language/typescript/tests/pending_promise_tests.rs`
  pins the withdrawn spellings beside awaited and synchronous twins;
  `crates/ripr/tests/typescript_unawaited_async_owner.rs` runs `ripr check`
  for each assertion library, a method, a CommonJS object method, an async
  iterator and the suggested shape on each output format. Fixtures
  `typescript_vitest_unawaited_async_owner` and
  `typescript_vitest_awaited_async_owner_control` are RIPR-SPEC-0108
  honesty-corpus cases.

- #17759 (collapsed conditional):
  `crates/ripr/src/analysis/language/typescript/tests/collapsed_ternary_tests.rs`
  pins the reader (both kept arms, argument and arrow positions, nested
  conditionals, and the replaced-arm, equal-arm, literal-condition and
  regrouping refusals); `crates/ripr/tests/typescript_collapsed_ternary.rs`
  runs `ripr check` on the issue shape, an empty `proto`, a truthy `proto`
  that keeps `exposed`, the true-arm collapse, a guarded return and a
  conditional inside a larger expression (both withheld), a changed false
  arm only, and arms that differ only by whitespace inside a string, a nested
  template or a regex literal (still a collapse, withheld when not entered),
  and, for #20257, an arm that moved into a guard or a changed callee and the
  absence of a repair packet. Fixtures `typescript_vitest_collapsed_ternary_unentered` and
  `typescript_vitest_collapsed_ternary_entered_control` pin the production
  `check` output and are RIPR-SPEC-0108 honesty-corpus cases.

- #17137 (rule 6a): `crates/ripr/tests/javascript_shared_keyword_token.rs`
  runs `ripr check` on a chaining-identity test whose local is initialized
  from a call passing `false`, `true`, `null` or `undefined` (one-hop alias
  and direct forms), each `weakly_exposed` on a constructor default change,
  and on an owner-call alias control that stays `exposed`. Fixture
  `javascript_chain_identity_shared_boolean` pins the production `check`
  output and is a RIPR-SPEC-0108 honesty-corpus case.

- #20609 (rule 2, CommonJS bindings on the chain):
  `crates/ripr/src/analysis/language/typescript/tests/cross_module_entry_tests/commonjs.rs`
  runs `analyze_diff` on the micromatch/picomatch package shape: every export
  form of the owner and both barrel forms read `static_unknown`, a direct
  `require` of the owner keeps its own verdict, and each binding that may not
  hold the owner, or a fourth edge, reads `no_static_path`.
- #20723 (differential evaluation through a same-module caller):
  `crates/ripr/tests/typescript_entry_differential.rs` pins the credited edit
  shapes through `check` with a withheld twin for each, and
  `classifier/entry_differential/tests.rs` pins evaluator results printed by
  Node, the unmodeled constructs and module shapes, and the edit shapes.
- #13592 (rule 2, cross-module continuation): `crates/ripr/src/analysis/language/typescript/tests/cross_module_entry_tests.rs`
  pins the credited chains (a direct, barrel-imported, renamed, default and
  private-helper-via-export import; a three-module chain; the exact three-edge
  bound) against each refusal (a shadowing parameter, local, inner function and
  callback parameter; a same-named helper of an unrelated module; an ambiguous
  star export; a mocked helper, importer or barrel; a fabricating spy; an alias,
  `.call`, computed, value-pass and reassigned use; a name only mentioned; a
  namespace and a type-only import; four edges; a helper no tested export
  reaches). Each negative asserts its positive twin first, and the parsed owners
  and resolved entries are asserted before any class. Fixtures
  `ts_cross_module_reach_chain` and `ts_cross_module_reach_shadowed` pin the
  production `check` output.

- #21732 (rule 31): `crates/ripr/tests/typescript_wait_for.rs` pins the
  credited spellings against the same assertion outside `waitFor`, and each
  refusal (unawaited, caught, conditional, early exit, negated, call count,
  last call, floating inner matcher, a value the test already holds, project,
  `react-hooks`, re-declared and shadowed `waitFor`). Fixtures `typescript_wait_for_awaited_payload` and
  `typescript_wait_for_unawaited_payload` pin the production `check` output
  and are RIPR-SPEC-0108 honesty-corpus cases.

## Implementation Mapping

- #20484: `returned_array_effect.rs` owns the bounded evaluator and the
  credited assertions; `classifier.rs` confirms only those in the
  effect-family observation guard.
- #17571 (rule 7a): `rtl_screen_query.rs` (`ts_rtl_screen_query_facts`,
  joined to the shared `PinFacts`, and `ts_component_text_recommendation`).

- #20723: `classifier/entry_differential.rs` owns the edit, test-file and
  alteration reading, `entry_differential/machine.rs` the evaluator, and
  `classifier.rs` admits the credit only for the same-module-caller unknown.
- #10157: `call_removal_guard.rs` owns parsed receiver/order witnesses;
  `classifier.rs` admits only its additional call-deletion credit.

- #9685 (decision 20): `oracle.rs` (`catch_only_rethrows_caught_error` in
  the `TryStatement` arm) and `rethrow_wrapper.rs` (`expand_rethrow_wrappers`,
  run before the assertion-helper expansion in `extract_tests_with_expansion`).
- #9434 (rule 16): `oracle.rs` (`call_expression_is_expect` for
  `expect.soft`, the `step` arm of `collect_nested_callback_assertions` with
  `TypeScriptAssertionBindings::playwright_tests`, and the `ThrowsRegex` /
  `RejectsThrowRegex` payloads read by `error_payload_credits`),
  `ternary_arm_guard.rs` (`ts_ternary_threshold_move`) and
  `ts_threshold_move_witnessed` in `classifier.rs`.

- #9435 (rule 15): `probe_shape.rs` (`declared_arrow_value_body`),
  `returned_state_guard.rs` (`ts_returned_state_change`),
  `ternary_arm_guard.rs` (`ts_ternary_arm_change`),
  `loop_bound_guard.rs` (`ts_loop_bound_change`), and the witnesses
  `ts_arm_change_witnessed` and `ts_loop_bound_witnessed` in
  `classifier.rs`, which promote the probe shape to `ReturnValue` before the
  verdict ladder runs.
- #7315: `expect_assertion_from_expression` reads the rejection modifier and
  concrete expected argument; `TypeScriptAssertionBindings` supplies the
  explicit runner import and existing scope filter. The existing
  `ts_oracle_kind_matches_seam` authority handles the resulting error kind,
  and `literal_rejection_credits` in the shared error-payload guard owner
  reads the pinned reason for error-branch liveness.
- `crates/ripr/src/analysis/language/typescript/oracle.rs`: rules 2 to 4, 9
  and 10
  (`expect_call_from_assertion_inner`, `call_expression_is_expect`,
  `oracle_for_matcher`, `safe_error_class_payload_text`).
- `crates/ripr/src/analysis/language/typescript/suite_factory.rs`
  (`expand_suite_factories`, rule 13) and the rerun in `tests_extract.rs`
  (`extract_tests_expanding_suite_factories`).
- `crates/ripr/src/analysis/language/typescript/helper_inline.rs`
  (`inline_test_helpers`, rule 19), reached from the same rerun.
- `crates/ripr/src/analysis/language/typescript/tests_extract.rs`: rule 12
  (`referenced_callback_function`, `function_used_only_as_test_callback`);
  rule 1 (`test_from_statement`, `describe_body_from_statement`) and the
  `expect` binding facts rule 3 reads.
- `crates/ripr/src/analysis/language/typescript/owners.rs`:
  `mark_default_object_members` (decision 15); `related_tests.rs`
  `import_references_owner_call` and `tests_extract.rs`
  `default_member_only_locals` (the whole-file use check), and
  `classifier.rs` `owner_namespace_receivers`, read the marker.
- `crates/ripr/src/analysis/language/typescript/related_tests.rs`: rule 5
  (`direct_owner_call_has_declaration_anchor`,
  `owner_name_shadowed_by_unrelated_import`) and the owner bindings
  rule 7 reads.
- #8567: `crates/ripr/src/analysis/language/typescript/class_entries.rs`
  (`assign_class_entries`) records the same-class entries on each instance
  method owner; `related_tests.rs` `module_entry_owner` turns an entry into
  the receiver-call stand-in that tier 2 checks, and
  `tests/class_entry_tests.rs` pins the credited chains against each shape
  that records no edge.
- #13592 (closure continuation): `module_entries.rs` records closure edges
  (`References`, `reassigned_names`) and closure entries
  (`reachable_through_closures`, `MODULE_CLOSURE_MAX_HOPS`), `owners.rs` gives
  call-built constants their closure entries, `related_tests.rs`
  `ReExportIndex::cross_module_entries` continues them across importers, and
  `classifier.rs` reads opaque-only reach (`module_entry_reach_is_opaque_only`)
  as `static_unknown`. `tests/closure_entry_tests.rs` pins the credited shapes
  (a passed reviver and comparator, a combinator-built constant, its callback
  and its combinator, a function both called and passed, an importer chain)
  against each refusal (a parameter, local, inner function, nested callback
  parameter, reassignment and type-position reference; the hop bounds; a test
  of an export that reaches nothing; a mocked module).
- #17560: `exported_class_members.rs` (`exported_class_members`) admits the
  members of an exported class; `module_entries.rs` makes each an entry node
  carrying `TypeScriptModuleEntry::exported_class`; `related_tests.rs`
  `module_entry_owner` builds the class member stand-in, and
  `cross_module_entries` keys the member under its class and ends the chain
  there.
- #13592: `module_entries.rs` (`module_entries_and_outbound`) records, from the
  same module graph as the entries, the imported bindings each export's code
  bare-calls (`OutboundImportCall`, persisted in `ModuleExportFacts`);
  `related_tests.rs` `ReExportIndex::cross_module_entries` resolves them through
  `resolve_export` for owners of changed files (capped at
  `MAX_CROSS_MODULE_ENTRIES`, disclosed through `CrossModuleEntries` and
  `OwnerLineContext::cross_module_fan_in_limited`),
  `reaching_module_entry_positions` refuses a test that mocks or fabricates the
  chain and records the reached entries on the candidate, and `classifier.rs`
  reads cross-module only reach as `static_unknown` with its own discriminate
  summary and next step.
- `crates/ripr/src/analysis/language/typescript/classifier.rs`: rules 6
  and 7 (`ts_changed_value_is_observed`,
  `ts_observed_local_aliases_owner`), and rule 8's `static_unknown` arm
  in the verdict ladder.
- `crates/ripr/src/analysis/language/typescript/static_limit.rs`: rule 8
  (`static_limit_for_change`, `imported_symbol_call`,
  `named_limitation_for_static_limit`).
- `crates/ripr/src/analysis/language/typescript/oracle.rs`:
  `mock_paths_from_candidates` projects file-local mock registrations;
  `offpath_mocks.rs` adds the inherited ones that bear on the owner. Rule 8
  also reads mocks from the governing runner setup. An inherited module
  matches the changed-line callee by import identity, including resolved
  aliases; an external package and a relative file with the same basename
  are distinct. A weak finding retains its verdict and names the substitution
  when every reached test uses it (#18083).
- #8569: `crates/ripr/src/analysis/language/typescript/guard_entry_guard.rs`
  reads the enclosing conditions and evaluates literal call inputs;
  `ts_unentered_guard` in `classifier.rs` applies it as a post-ladder rule in
  `ts_apply_post_ladder_rules`, withdrawing the credit only on proof.
- #18263: `crates/ripr/src/analysis/language/typescript/guard_entry_guard/jsx_prop_arm.rs`
  reads the changed JSX ternary arm and each render's literal props;
  `ts_unrendered_jsx_arm` in `classifier.rs` applies it beside
  `ts_unentered_guard`.
- #15306: `crates/ripr/src/analysis/language/typescript/literal_arm_return_guard.rs`
  reads the owner's literal returns and the related assertions' expected
  values; `classify_resolved_owner` in `classifier.rs` withholds
  `observation_confirmed` when the changed arm is unpinned (extended by #21823).
  `crates/ripr/src/analysis/language/typescript/owner_load_paths.rs` shows
  that tests reach the owner only through the calls the rule has read.
- #18936: `crates/ripr/src/analysis/language/typescript/returned_literal_pin_guard.rs`
  reads the changed literal return and the related assertions' expected
  values; `classify_resolved_owner` in `classifier.rs` withholds
  `observation_confirmed` when every one of them already expects the literal.
  `pure_reads.rs` beside it decides whether an expression, and every function
  it calls, only computes a value, `returned_clause_guard.rs` works out the
  result a changed condition keeps, and `imported_recorders.rs` reads the
  files a related test imports from.
- #17759: `crates/ripr/src/analysis/language/typescript/collapsed_ternary_guard.rs`
  reads the collapsed conditional; `ts_return_change_witnessed` and
  `ts_collapsed_arm_witnessed` in `classifier.rs` evaluate observed literal
  owner calls (`literal_eval::collapsed_arm_differs`), and
  `ts_apply_post_ladder_rules` withdraws credit only without a witness.
- #15393: `crates/ripr/src/analysis/language/typescript/unused_default_guard.rs`
  locates the changed default and reads call arguments; `ts_unused_default`
  in `classifier.rs` applies it in `ts_apply_post_ladder_rules` and the
  infection stage, withdrawing credit only on proof.
- #21212: `crates/ripr/src/analysis/language/typescript/rewritten_owner.rs`
  finds the whole-result assertion and refuses the concrete gaps;
  `classify_resolved_owner` in `classifier.rs` asks it last, only for a weak
  finding whose limitation is still the ladder's own.
- #16969: `crates/ripr/src/analysis/language/typescript/dropped_operand_guard.rs`
  reads the dropped operand; `ts_return_change_witnessed` in `classifier.rs`
  evaluates observed literal owner calls and `ts_apply_post_ladder_rules`
  withdraws the credit unless one decides it.
- #13726: `ts_collapsed_condition` in `dropped_operand_guard.rs` reads the
  collapsed condition; `ts_apply_post_ladder_rules` withdraws the credit for
  every family unless `ts_return_change_witnessed` finds a deciding call.
- #13750: `unresolved_binding_may_be_owner_module` in `related_tests.rs` and
  the `NON_LITERAL_LOAD` entry of `dynamic_load_specifiers` in
  `tests_extract.rs` widen `default_object_second_binding`.
- #21212: `single_value_matcher` in
  `crates/ripr/src/analysis/language/typescript/one_value_check.rs`,
  asked by the Jest, AVA and chai assertion builders in `oracle.rs`.
- #21457: `crates/ripr/src/analysis/language/typescript/unseen_write.rs`,
  asked by `push_argument_guard.rs`.
- #21920, #21921: `CallbackChange` in
  `crates/ripr/src/analysis/language/typescript/callback_argument.rs`,
  asked by `push_argument_guard.rs`, and by `mock_payload_guard.rs` for
  #21918 (RIPR-SPEC-0247 rule 1). `old_owner.rs` reads the old function.
- #17137: `identifier_tokens` in `classifier.rs` skips `VALUE_KEYWORD_TOKENS`.
- #12459: `crates/ripr/src/analysis/language/typescript/added_guard_witness.rs`
  finds the assertion that holds only because of an added guard
  (`ts_added_guard_observer_index`), over both versions of the changed file;
  `added_guard_witness/exits.rs` reads what each exit can give and
  `added_guard_witness/test_run.rs` whether the assertion always runs.
- #20858: `classifier.rs` also marks `input_not_shown` after any other
  post-ladder rule lowers a finding, and for a ladder reading that asks for
  another input, because a target shape copied from a tested call would pass
  on both versions. A rule whose remedy is a stronger assertion on the same
  call sets `observed_call_suffices` and keeps its shape, and a changed
  predicate comparison keeps its boundary input (`n == 100`).
- #17417: `crates/ripr/src/analysis/language/typescript/added_alternative_guard.rs`
  reads the added alternative (`ts_added_alternative`) and its witness
  (`ts_added_alternative_witnessed`); `ts_apply_post_ladder_rules` in
  `classifier.rs` withdraws the credit and marks the verdict
  `input_not_shown`, which leaves `missing_discriminators` empty so the
  repair packet stays withheld.
- #18085, #22401: `crates/ripr/src/analysis/language/typescript/nest_testing_module.rs`
  (`testing_modules`, `resolved_class`) and `angular_test_bed.rs` beside it
  (`injected_class`, `created_component`), asked by `tests_extract.rs`.
- #22417: `crates/ripr/src/analysis/language/typescript/class_helpers.rs`,
  asked by `tests_extract.rs` and `nest_testing_module.rs`; cases in
  `tests/class_helper_tests.rs`.
- `crates/ripr/src/analysis/language/typescript/actionability.rs`:
  unchanged.

## Metrics

- `typescript_oracle_reach_acceptance_mismatch`: acceptance examples whose
  reported kind, strength, relation or class differs from this spec; must
  be zero.
