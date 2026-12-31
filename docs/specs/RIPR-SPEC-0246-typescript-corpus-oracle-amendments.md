# RIPR-SPEC-0246: TypeScript corpus oracle amendments

Status: proposed

Owner: product / analysis

Created: 2026-10-11

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #6654 (TypeScript corpus cases scored false after RIPR-SPEC-0243)
- #5506 (TypeScript custom matchers)
- #9874 (bounded retry-loop call-count credit)

Linked PRs:

- #6686 (TypeScript verdict corpus)
- #6798 (RIPR-SPEC-0243 rules)

Support-tier impact:

- No tier change. TypeScript stays Preview. Rules 1 and 3 remove credit:
  a finding may move from `exposed` to `weakly_exposed`. Rule 2 adds credit
  in every repository, for three callback forms that run before the test
  settles. Corpus mutation evidence (#6686) motivated it: in those forms
  the uncredited reading was a false actionable verdict, and a collected
  assertion is the same evidence as a top-level assertion with the
  substituted value.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No schema version bump. No new oracle kind, strength, class, relation
  reason or limitation name.
- Amends RIPR-SPEC-0243: the Non-Goal "no collection of assertions inside
  nested callbacks or subtests" now excepts the three rule 2 forms, and
  acceptance example 10 reads `exposed`.

## Problem

After RIPR-SPEC-0243 the TypeScript verdict corpus scores 21 of 101 cases
false: 19 of 62 discriminated cases false actionable and 2 of 39
non-discriminated cases false exposed. Each remaining case follows a rule
RIPR-SPEC-0243 states, so the fix for each is a spec decision, not an
implementation bug.

| Corpus case | Today | Runtime truth |
|---|---|---|
| `jest-mined-toequal-copy-not-identity`: `return cfg` becomes `return { ...cfg }`, test `expect(readySettings(cfg)).toEqual(cfg)` | `exposed` | the copy passes `toEqual` |
| `jest-spec0234-ex10`: `[150].forEach((v) => { expect(priceEx10(v)).toBe(140); })` | `weakly_exposed` | the edit fails the test |
| `jest-order-assert-in-then`: `return orderTotal([10, 20]).then((total) => { expect(total).toBe(30); })` | `weakly_exposed` | both mutants fail the test |
| `nodetest-member-subtest`: `await t.test("...", () => { assert.strictEqual(memberPrice(30), 25); })` | `weakly_exposed` | both mutants fail the test |
| `mocha-before-hook-trimmed-name`: `names.push(name.trim())` becomes `names.push(name)`, a mocha `before` hook calls `register("  alpha ")` and a test reads the state through `registered()` | `weakly_exposed` | the edit fails the test that reads the hook's state |

## Behavior

**Rule 1. A copy-for-identity change needs an identity matcher.** When the
changed line's removed text is `return x` and its added text is
`return { ...x }`, `return [...x]`, `return Object.assign({}, x)` or
`return structuredClone(x)` for the same identifier `x`, or the reverse,
the change alters the identity of the returned object. For a plain object
or array a structural matcher (`toEqual`, `toStrictEqual`, `deepEqual`,
`deepStrictEqual`, chai `eql` or `deep.equal`) passes on both versions.
An `exposed` ladder result then reads `weakly_exposed` unless a related
test asserts on the owner call's result itself (`expect(owner(...))` with
nothing after the argument list, not a member, index or optional chain on
it, nor a local) with a matcher that compares objects by identity, against
a non-literal expected value. Built-in identity matchers are `toBe`,
`strictEqual` and AVA `t.is`. A same-file custom matcher that
RIPR-SPEC-0262 credits also compares by identity, because its `pass`
requires `received === expected`; the assertion carries that property
rather than inheriting it from `exact_value` (`toEqual` shares that kind)
or from a widened matcher-name list. A literal such as `toBe(null)` or
`toBeSame(null)` pins a branch, not the returned object. chai `equal`
does not count, because the recorded matcher does not carry the `.deep`
flag (fail closed). A refused or non-strict custom matcher does not
count. Any
other change on the line, such as an added or overridden field, is not
copy-only and keeps the ladder result. Rule 1 runs before RIPR-SPEC-0243
rule 8, so a copy-only change reads `weakly_exposed` even when rule 8
would read `static_unknown`.

Known limit: when the returned value is a class instance, a `Set` or a
`Map`, a copy also changes its prototype or type, so `toStrictEqual` can
tell the two apart. Static evidence does not know the runtime type, so
rule 1 still demotes. That costs a false gap, never false credit.

**Rule 2. Three nested callbacks run before the test settles.** Their
assertions are collected as the test's own:

- `[<literal>, ...].forEach((v) => body)`: an inline array of at most 64
  literals (the RIPR-SPEC-0243 rule 11 literal set), each on one line,
  and a callback that is neither `async` nor a generator, with exactly
  one plain parameter. Each element reads as one case, the body with `v`
  replaced by the element, exactly as a rule 11 table row. An element may
  instead name a `const` that the enclosing test or callback body declares
  once at its own top level, before the call, as one of the RIPR-SPEC-0247
  rule 2 literal `const`s whose literal is also a rule 11 cell on one line;
  it reads as that literal. That excludes `0`, `1`, booleans, `null`,
  `undefined`, bigints and numeric or empty strings, which rule 2 does not
  pin, and templates, which are no cell. A `let` or `var`, an object or
  call value, a later declaration, or a name redeclared in a nested block
  reads as a non-literal element.
  (Added 2026-10-14.) A synchronous
  `return expect(...)` still runs and is collected, but a promise returned
  from the body does not reach the runner, because `forEach` discards it,
  so a `.then` returned there is not collected.
- `return p.then((v) => body)` or `await p.then((v) => body)`, with a
  single argument, a receiver `p` on one line in which `then`, `catch`
  and `finally` never appear as a word and whose member chain has no
  computed step (a computed name such as `"th" + "en"` cannot be read),
  and no body declaration that captures a name `p` reads at a direct
  reference or parameter-substitution site: the runner waits
  for the returned or awaited promise, so the body runs before the test
  settles. With one plain parameter the body reads with `v` replaced by
  `(p)`, the expression whose resolved value the assertion observes. With
  no parameter the body is collected as written.
  An ordinary test registration's expression-bodied arrow, such as
  `test("total", () => p.then((v) => body))`, returns that whole expression
  and reads it under the same returned-promise rules. This uses the arrow's
  AST body kind, not the presence of `.then` in its text. A block without
  `return`, a `void` or sequence expression, an uncalled arrow, and a promise
  returned from a discarded `forEach` callback gain no credit. Literal table
  expansion and nested callback return analysis retain their existing bounds.
  Inline plain declarations after a brace or semicolon obey the same binding
  guard as multiline declarations. A binding in an independent nested block
  does not capture a reference or substitution outside that block. Declarator
  names themselves are not uses, including non-first declarators. The shared
  lexical scope model retains its documented regex and cross-block `var`
  limitations; this is not general promise or binding dataflow analysis.
  In a returned or awaited `.then` callback, a receiver name declared with
  `var` at any block depth belongs to the callback's function scope. The
  existing AST hoisting collector therefore refuses its substitution, even
  outside the declaration's nested block. It does not enter independent
  nested function bodies. This callback guard does not claim to repair the
  shared lexical scanner's function-scoping limits in other consumers.
- `await t.test(name, [options,] (t2) => body)`, where `t` is the test
  callback's own receiver, `name` is present and is a string or template
  literal, and
  `options` is an object literal with no `skip` or `todo` key and no
  spread: node:test runs an awaited subtest inside its parent, and a
  failing subtest fails the parent. The body is collected with `t2` as its
  receiver.

Anything else collects nothing, as before. That includes a non-literal or
empty array; an `async` or generator `forEach` callback, or one without
exactly one parameter; a `.then` whose promise is neither returned to the
runner nor awaited (it may settle after the test); a `.then` with a
rejection handler (it can swallow the change), a chained or multi-line
receiver, or a body binding that captures a receiver name; a subtest that is
not awaited, not on the test's receiver, or skipped or todo (a todo
failure does not fail the parent); an un-awaited, un-returned
`expect(..).resolves|rejects..` statement (#11535); and any body the rule 11 row reader
refuses. A subtest with no name, a non-literal name, or options without a
name is also refused.

**Rule 3. A dropped spread override needs an input that lacks it.**
(Added 2026-10-14.) When the changed line's removed and added text are
`return { ...x, <entries> }` on one line, the first entry of both is the
same spread `...x` of an owner parameter `x`, and one side has exactly one
more entry `k: L`, a plain or quoted key with a literal value (a number,
a string with no escape and no quote character inside, `true`, `false`
or `null`; numbers compare by value and sign, so `-0` is not `0`), and
`k` is not `__proto__` (which sets the prototype), the change only sets
or drops that field. Other entries must be `key: value` pairs (a
shorthand entry stops the rule), match in order, and hold no second
spread and no second `k`; the object may hold no comment outside a
string. The owner must never rebind `x` (the RIPR-SPEC-0248 rule 1
stability check), write, delete or call a member of `x` (`x.reset()`
hands `x` to the method as `this`), or pass `x` itself to a call, since the object it spreads would then not be the input the test
wrote. An input whose `k` already holds `L` comes back equal on both
versions, however exact the matcher is.

The rule reads every owner call whose whole result a strong
`exact_value`, `whole_object_equality` or snapshot assertion observes (as
RIPR-SPEC-0248 rule 1 does). Its argument for `x` is read when it is an
object literal, inline or a name the test binds once by
`const name = { ... }` (a type annotation is allowed) and by no `let` or
`var`, at the top of a block that holds every later mention. The name
must otherwise appear only after it, as a member read, or as a whole
argument of `expect`, of a matcher on `expect(...)` (`.toEqual(cfg)`,
`.not.toBe(cfg)`) or of the owner call (bare, renamed or through its
module). Any other use (a member write, including a destructuring or
`for` loop target, or a `delete`, a cast, an alias, a
helper or method call, including a call of one of its members such as
`cfg.arm()`, an array or object entry, a callback or `catch`
parameter of the same name) makes the input unreadable, and so does an
entry whose value is a function, which the test could call to set the
field.
That input lacks the field when it has no `k` entry and no spread,
computed, method or accessor entry, or when its last `k` entry holds
another literal. A strong assertion whose subject is exactly the `k`
member of an owner call (`owner(cfg).k`, `owner(cfg)?.k`,
`owner(cfg)["k"]`, with nothing after it and no `await`) also counts when
its input lacks the field; on any other input it is not an observation. If
one such input lacks the field, the ladder result stands. Otherwise, when
at least one whole-result call is observed, an `exposed` ladder result
reads `weakly_exposed`, whether every input carries `k: L` or some input
cannot be read. With no observed whole-result call the ladder result
stands. Rule 3 runs after RIPR-SPEC-0243 rule 8 and before RIPR-SPEC-0248
rule 1, on the same value seams.

**Rule 4. A refused nested callback holding an `expect(` is unknown, not a gap.**
(Added 2026-10-21.) When every oracle-eligible related test collects no
assertion, has assertion admission `assertion_like_present_but_unresolved`,
and its body holds an `expect(` (or a `node:assert` call, `assert.` or
`assert(`, #9686) inside the argument span of a `.then(` or
an `forEach(async` call that is tied to the owner (the owner is called in
that span or in the statement's receiver before it) (the forms rule 2
refuses; comments and string contents are ignored), the finding reads
`static_unknown` instead of `weakly_exposed`, with a missing note saying whether
a test checks the changed behavior is not established either way, and a stop reason
`gap_evidence_unresolved`. Any other unresolved cause (a
shadowed `expect`, a no-op helper) stays `weakly_exposed`. Rule 4 removes an
actionable gap and credits nothing.

Rule 4 also covers a floating `expect(<owner call>).resolves|rejects..`
statement with no `await` or `return` (#11535): it collects nothing and, with
no other credited assertion, reads `static_unknown`. The rule is
jest-derived and conservative for vitest. Known limits (accepted
over-demotions): a test using `expect.assertions(n)`, an expression-bodied
subtest, and a function-reference callback. A mixed test, with a floating
assertion plus an awaited assertion on something unrelated, keeps a credited
unrelated assertion and reads `weakly_exposed`: the floating assertion is
not credited and the unrelated one does not bind the owner.

The receiver is the call chain the `.then(` hangs from. When the `.then(`
leads its own line (the prettier layout) the receiver runs back through the
lines that continue the chain (they begin with `.`, even when several steps
such as `.catch(...).then(` share one) and the one line that
opens it, and stops at a line holding a `;` (which is not read) or a blank
line, so an earlier statement is never read as the receiver. The owner call may be a bare call, a member call
whose whole receiver is an identifier chain (`this.owner(x)`, `ns.owner(x)`,
`a?.owner(x)`), or a generic call (`owner<T>(x)`); a call or index step anywhere in
the receiver (`f().owner(x)`, `f().a.owner(x)`, `a[0].owner(x)`) is some other receiver and
does not tie (#9354).

**Rule 5. An edit to a fallback `??` operand needs an input that reaches it.**
For an option parameter defaulting to `{}`, a direct equality on a call that
omits the parameter observes a promise or iterator when the function is
asynchronous or a generator. If every related test compares only the direct
call and the sole return changes the literal in `options.key ?? literal`,
`exposed` becomes `weakly_exposed`. For a binary operation on the fallback,
this applies only when the literal comparison misses both computed results.
An awaited or resolved promise, an advanced iterator or another use of the
call keeps the earlier reading (#19164).

(Added 2026-10-22, #9437.) When the changed line's removed and added text are
both `return a ?? b ?? ...;`, or both `const x = a ?? ...;` / `let x = a ?? ...;` with the same head (#15357) (operands are `param?.prop`, `param.prop` or a
literal; no `||`, `&&`, ternary, call or bracket; at least two operands) and
exactly one operand after the first differs, the change decides the result
only for an input whose earlier operands are all nullish. Every earlier
operand and the property reads of the changed operand must be reads of one
owner parameter that is never rebound or written (the rule 3 stability
check). The rule reads every owner call whose whole result a strong
`exact_value`, `whole_object_equality` or snapshot assertion observes. Its
argument for that parameter is read when it is an object literal (inline or
a once-bound local, as in rule 3), `undefined` or `null`. An input reaches
the changed operand when each earlier property is absent, `null` or
`undefined`; it tells the versions apart when the old and new operands then
read different values (absent, `null` and `undefined` all read as nullish).
Null and `undefined` are interchangeable only for an operand that falls
through to a later one; for the final operand, whose value is returned,
they differ. A missing key that names an `Object.prototype` member
(`constructor`, `toString`, ...) is unreadable, not absent, and a
parameter with a default value (`function f(person = {...})`) or an
unreadable parameter list fails open. An empty-object default
(`person = {}`) is read: an explicit `undefined` argument then reads as
`{}` (so an inherited member stays unreadable), and an omitted argument is
unreadable (#15357). Only direct owner calls with a strong whole-result assertion count, so a
test routed through a wrapper is ignored (a false gap, never a false
credit). A `__proto__` entry in an argument literal is unreadable.

For a synchronous one-parameter function whose only statement returns
`options.x ?? literal`,
the exposure check also reads a sole spread `{ ...opts }` that copies a
non-nullish literal `x` (#19250). The synchronous `test` or `it` callback
must declare the one-property object as a local `const`, then use it once
in the asserted call. This copy can withhold exposure. It cannot supply
missing-input guidance. An accessor, another use, a write, or another
entry in the copy withholds the inference.

If one observed input tells them apart, or any observed input cannot be read
(another spread, a non-literal value, a non-literal argument, a non-optional read
of `undefined`), the ladder result stands. Otherwise, when at least one
whole-result call is observed, an `exposed` ladder result reads
`weakly_exposed` with the missing line that no related test passes an input
that reaches the changed operand. With no observed whole-result call the
ladder result stands. `||` chains are not read (falsy values differ from
nullish ones) and keep the ladder result. Rule 5 runs after rule 3 and before
RIPR-SPEC-0248 rule 1, on the same value seams, and removes credit only.
When a `weakly_exposed` finding has no other missing check and the change
is a single literal default operand (`a ?? <literal>`) that every observed
call leaves unreached, the missing check names a call of the owner without
that property, asserting the result of the new default (#15357).
Closing that check (#19024): a `weakly_exposed` finding for the same single literal
default reads `exposed` when a related test calls the owner with the property
provably omitted (no argument at the options position, or an inline object
literal with no such key and no spread; options passed by variable, spread or
call do not count) and a strong exact-value assertion compares the call's whole
result with a literal. The owner's parameter must be stable with no default
other than `{}`. The grammar is closed; anything not listed stays
`weakly_exposed`:

- The owner is neither `async` nor a generator: no `async` word or `*` marker
  in its header and no `async`, `await` or `yield` in its body.
- The changed statement is a top-level statement of the owner body (not inside
  an `if`, loop, `try`, closure or nested function) and is either the owner's
  first `return` or a `const NAME = ...` declaration (not `let` or `var`).
- The owner's first owner-level `return` is a statement of its own: the
  previous significant character is `;`, `}` or the start of the body (never
  `)`, `else`, `do` or a label `:`, so `if (..) return`, `for (..) return` and
  `else return` do not count), and its expression starts on the same line as
  `return`. Any `return` ahead of it, at any depth outside a nested function,
  refuses.
- For the direct form the changed line is that whole `return` statement (no
  trailing operator or comma operator).
- For the `const` form, `NAME` is declared once in the owner (no other
  `const`/`let`/`var`/`function`/`class` of that name, no parameter, no binding
  or assignment pattern, no assignment or update), and the first `return` comes
  after the declaration and returns exactly `NAME`, `NAME ? <a> : <b>` or
  `!NAME ? <a> : <b>`: the local itself, or a conditional whose condition is
  the local or its negation. The name is followed only by the end of the
  expression or by a single `?` that is not `?.` or `??`. Call arguments, `+`
  concatenation, object, array and template literals, `as`, `typeof`, `void`,
  `&&`, `||`, a comma operator and a closure in the expression are not
  admitted.

A shape the adapter cannot read stays `weakly_exposed`. A
projection (`.length`), truthiness check, discarded result or non-literal
expected value stays `weakly_exposed`. The old and new results are not
evaluated, so this is static exposure evidence, not a runtime outcome.

For an `infection_unknown` literal fallback edit (#10705), the same bounded
reader can name an object to try without upgrading the classification. If the
strong whole-result calls it reads all supply a non-nullish property, the
infection summary describes only those calls. Other calls can exercise the
fallback. The missing input and preview card name the owner, the object
parameter, the property to omit and the new fallback literal. The check
digest and repair refusal use the same input guidance. The packet stays
closed. An input with a missing or unreadable property, a parameter object
that escapes or can be mutated, a property inherited from Object.prototype,
or equal old and new literal values with different spellings cannot establish
this guidance. Neither can an owner with a `return` or `throw` above the changed
line, such as `if (options.max === undefined) return 0;`: that exit can take
the omitted case before it reaches the fallback. The changed line must also be
a statement of the owner's own body: inside a condition, loop, `switch` or
callback, such as `if (options.max !== undefined) { return options.max ?? 20; }`,
the omitted case may never run it.

**Rule 6. A `catch` arm no related test can reach needs a throwing call.**
(Added 2026-10-22, #9437.) When the changed line is located exactly in the
owner's source and sits inside a `catch` clause or the body of a function
passed to `.catch(`, and every related candidate is a direct, aliased or
imported owner call whose test file has no module mock, imports only the
owner and test frameworks, and holds no throw-capable text (`reject`,
`throw`, `error`, `exception`, `fail`, `abort`, `timeout`, `catch`, `boom`,
compared case-insensitively over the whole file including strings and
comments), an `exposed` ladder result reads `weakly_exposed`. The missing note
says the catch arm is never exercised by the related tests. The code the catch guards (the `try` body, or the receiver text before
`.catch(`) must also be plain: every statement is exactly
`[return] [await] param(<identifier or literal arguments>)` for an owner
parameter. Any operator on the call result (`0 in read()`, `read() + 1`,
`instanceof`, unary), `new`, `throw`, member access (`JSON.parse`, `fs.x`,
`obj.m()`), indexing or nested call is refused, because it can fail on its own
without a test saying so. The `catch` keyword must follow a closing `}`
(a method named `catch(x) {` is not a clause), and a `catch (e) {` header
line or any changed line starting with `}` is excluded. The throw-capable
text list also holds `invalid`, `bad`, `malformed`, `corrupt`, `parse`,
`missing`, `nonexist`, `null`, `undefined`, `empty` and `nan`. Any piece the
rule cannot read keeps the ladder result.

Known limits (false gap, never false credit): an owner parameter that is
absent or not callable, a rejection built without throw-capable text
(`new Promise((_, r) => r(1))`), and destructured `catch ({ message })`
clauses are not modeled; each can leave a reachable arm read as
`weakly_exposed`. Rule 6 only removes credit and runs
after the #8569 unentered-guard rule.

A second, value-aware reading of the same arm (#17777): when the guarded code
is exactly one `[return] [const|let|var] [name =] JSON.parse(param)`
statement for an owner parameter, the throw-capable text list does not apply.
`JSON.parse` of a string throws only on text that is not JSON, so the arm is
unreached when every owner call of every related test (read by the same
caller enumeration as RIPR-SPEC-0248 rule 1) passes, at that parameter's
position with no spread at or before it, a single- or double-quoted string
literal with no escape that is valid JSON. The finding then reads
`weakly_exposed` and asks for a test that passes text that is not JSON. A
template, a variable, an escape, an empty or invalid text, any other
reference to `JSON` in the owner, or a call the enumeration cannot read keeps
the ladder result. A `try` header is recognized when the last line of the
text before its `{` is `try`, so code without semicolons is read, and a bare
`catch {` binds no parameter name.

**Constructor message fallback (#18992).** A changed assignment in an
`Error` constructor can be observed through `.message`. Read a module with
a single exported subclass and only a constructor. It assigns
`JSON.stringify(input)` to a local inside `try`, changes the catch assignment
from `String(input)` to a string literal, and interpolates only that local
in the message passed to `super`.

The conversion itself may sit in a nested `try` with a last-resort literal
and no `finally`. A BigInt literal or a plain object made cyclic by one
self-assignment forces the first catch. Conversion to a string succeeds for
both inputs. The class import may come through a resolved barrel. The first
assertion of a direct Jest or Vitest case can witness the fallback even
inside nested suites. An exact string assertion
on `new Class(input).message` must match one of the two different messages.
That check witnesses the public return value and earns `exposed`. A
serializable input, an overwritten or shadowed local, or an expected message
matching neither version leaves the previous classification unchanged.

**Rule 7. A mocha setup hook that calls the owner makes the gap unknown.**
(Added 2026-10-22, #9496.) When all of these hold, a `weakly_exposed` result
reads `static_unknown` instead, with a missing note saying that a
synchronous mocha setup hook calls the owner outside every test body and
whether a test observes what the hook set is not established, and a stop
reason `gap_evidence_unresolved`:

- the ladder result is the strong-oracle arm whose observation guard fails
  to confirm the changed sink (no candidate witnesses it), the changed line
  is a side effect (`names.push(...)`, a call), and the finding carries no
  static limit, and is not the module-entry arm (an owner reached only
  through a same-module caller keeps its own verdict);
- a hook registered directly in the file or in a `describe` that encloses an
  oracle-eligible related candidate is `before`, `beforeEach` or
  `beforeAll`, is not `async` or a generator, takes no parameter (`done`),
  has a block body without `return`, and calls the owner. A hook in a sibling
  `describe` does not count. The call is read from the hook body with
  comments and string contents blanked, through the same owner-identity gates
  a test body gets (declaration anchor, shadowing, module mocks, spy
  fabrication, import source), and only a plain, aliased, imported or
  re-exported owner call counts;
- mocha provenance holds. Mocha's hooks are globals, so the file must import
  `mocha`, `chai` or a `chai-*` plugin and show no jest, vitest, bun, ava or
  `node:test` signal (an import, or a `jest.` / `vi.` member use anywhere in
  the file). The hook identifier must not be declared in scope or imported
  from anything but `mocha`. Its callable must remain known at that particular
  registration call, using the same parsed identity fact as receiver setup.
  A preceding write to the binding withholds the body; a later write cannot
  revoke an already registered callback, and a separate lexical binding does
  not replace it. Known-global member writes affect ambient bindings even when
  a local root may alias the global object. Only an immutable empty-object
  literal binding in the nearest lexical frame proves a disjoint root here;
  unreadable global keys and other local root values remain conservative.
  Parameter-default effects resolve before body-local declarations and root
  proofs are installed, in their parameter/outer environment. Parameter values
  are not evaluated to grant hook identity. All suite-call arguments precede
  invocation of its synchronous callback. Named Mocha hook imports also require
  their ambient delegate to remain known when invoked; an imported identifier
  alone does not shield the wrapper from preceding or argument-time global writes.
  Earlier completed registrations and independent runner imports stay valid.
  Comments and literal contents are not writes. Helper execution, uncertain or
  repeated registration order, self-referencing callbacks, hook-binding argument
  effects and restoration remain unresolved. This rule
  adds no hook-state evaluator and does not relax the existing receiver race
  or rebinding summaries.

The recommended next step then says a mocha setup hook calls the changed
owner outside every test body, that this evidence cannot show whether a new
assertion is needed (so the reader checks it by hand), and that no repair
packet is emitted. It does not say an assertion is unneeded: static evidence
that cannot settle reach cannot establish sufficiency either.

Rule 7 removes an actionable gap and credits nothing. It adds no relation,
oracle kind, relation reason, class or output field: the hook text is an
internal extraction fact, and the visible footprint is the missing line, the
discriminate summary and the stop reason. A hook the rule cannot read keeps
`weakly_exposed`. Known limits (a wrongly kept gap, never a credit): a
hook that returns, awaits or takes `done` and a hook behind a helper are not
read, and nothing here decides whether the test that reads the hook's state
discriminates the change; that credit is deferred (Decision 9).

**Rule 8. A counted-loop header change read only through a mock call count is
unknown unless the bounded retry-count witness applies.** (Added 2026-10-22,
#9496; amended by #9874.) When the old and the new changed line are both
counted `for (init; test; update)` headers that differ (a leading label
is skipped; whitespace beside brackets, commas and comparison operators is
ignored; literal contents and `+`/`-` spacing are not, and a header holding a
`/` is compared as written), and a related test that runs the owner asserts
the call count of a mock whose flow the rule cannot rule out of the owner, a
ladder result of `weakly_exposed` with a strong oracle reads `static_unknown`
with stop reason `gap_evidence_unresolved`, unless the bounded witness below
applies.

*Counted mock.* Only an assertion counts: a count read in the observed or
expected expression (`m.mock.callCount()`, `m.mock.calls.length`,
`m.callCount`, `m.calledTwice`, `m.getCalls()`), a local that holds one
(`const n = m.mock.callCount(); assert.equal(n, 2)`), a local that aliases
`m.mock` (`const { calls } = m.mock`), or `expect(m).toHaveBeenCalledTimes(n)`.
The mock is the root of the receiver (`other.m.mock.callCount()` counts
`other`). A count that no assertion reads cannot fail the test and asserts
nothing.

*Unresolved flow.* Owner binding and mock flow are separate. The owner names
come from `ts_owner_call_names`, plus a local whose declaration, assignment,
function or class mentions one (`const r = owner`, `const go = (f) =>
owner(f)`, `function go(f) { return owner(f); }`, `class H { go(f) {...} }`).
For methods, only receivers the test builds from the owner's class count
(`svc.retry`, or an inline `new Svc().retry`; a foreign `(new Other()).retry` is another binding, and a class that merely declares a method named like the owner does not mention it), and a same-named local cannot shadow the property (a bare `retry(fn)` is the method only when the test binds that name to it, `const retry = svc.retry.bind(svc)`). The mock
and every local assigned from an expression that mentions it (declaration,
assignment, destructuring, container, multi-line) are carriers, and a count
read through a local built from plain references to the mock (`const spy =
m`, `[m]`, `{ m }`) counts the mock too. The rule abstains when a statement
that mentions the owner also mentions a carrier, when a call that received a
carrier (including a callback body split across statements and its chained
`.then(...)`) mentions the owner anywhere in its span, or when a carrier is
used anywhere the rule cannot show is unrelated. The only unrelated uses are:
a plain local binding with no call around the mock, a direct invocation
(`m()`, but not inside a closure that is built to be handed on), a state read or configuration of the mock itself (`m.mock…`,
`m.callCount`, `m.calledOnce`), `expect(m)`, an argument of a call on an
observing receiver (`console`, `assert`, `expect`, `JSON`, `Math`, `t.assert`) or of
`assert(...)`, `String(...)`, `setTimeout`/`setInterval`/`queueMicrotask`, an argument of a member that
shares the owner's name on another receiver (`other.owner(m)`), and an
argument of a body-local function that does not reach the owner. Every other
callee is unresolved flow and abstains, so a call that may store or forward
the mock (`h.push(m)`, `outer.mockImplementation(m)`, `reg.register(m)`)
abstains. A member value (`owner(other.m)`), an object key (`{ m: x }`), a
callback or function parameter, or a `const`/`let`/`var` declared inside the callback, that rebinds the name (`async (m = g) =>
m()`) and text in a comment or string are not uses of the mock. A call count
on a mock that never leaves its declaration and its count reads stays an
actionable gap. The rule fires only when the ladder's oracle is strong, so
`expect(m).toHaveBeenCalledTimes(n)` (a medium oracle) abstains only beside a
strong assertion. An owner spelling the adapter does not link as a call
(`owner<T>(m)`, `owner!(m)`, `(0, owner)(m)`, `owner.call(null, m)`) has only
a heuristic relation (`ambiguous_related_test`) and never routes a repair
packet. Multi-line `for (` headers, `while`, and chained labels are not read.
The predicate-boundary witness does not apply to a loop header. Except for
the bounded witness below, neither a gap nor credit is established.
`for...of`, `for...in`, `while` and `if` changes are not read.

**Bounded retry-count witness (#9874).** A single-line replacement may read
`exposed` when the changed line is the new header in the current source file, which consists
of one exact async retry function: a zero-based, increment-by-one `<` loop calls its callback once in a `try`,
records the caught rejection, and throws it after the loop. Bounds can contain
the attempts parameter, unsigned decimal integers, grouping, addition,
subtraction and multiplication. For example, `3 - attempts` gives one call
when the test passes two attempts. Each expression path is limited to 16
nodes. All intermediate magnitudes must be at most 10,000. The old and new
counts must both be positive and differ. A direct, unconditional `node:test` test must
pass a fresh `mock.fn` whose async callback always throws a literal error,
await the matching `assert.rejects`, and compare that same mock's call count
to the old count using an unsigned decimal integer literal. The witness
records the test and count assertion line along with input and both counts. Source and test reads are
capped at 64 KiB and at most 16 related candidates are considered. Its file
grammar refuses unknown setup, skipped or exclusive registrations, unrelated
imports and other sibling test shapes. If any proof is missing, rule 8's earlier
abstention remains: aliases, dynamic inputs or counts, break, continue,
conditional execution, and other retry or runner shapes are not credited by
this witness. This is syntax-first evidence, not a general loop interpreter.

**Rule 9. A callback that must settle a `done` test is read as the test's own.**
(Added 2026-10-22.) When a test callback takes a first parameter `d` (mocha
`done`), a call in the test, other than the forms rule 2 reads, passes an
inline non-`async`, non-generator function whose body consists of
expression and declaration statements up to a top-level `d()` call with no
arguments, the statements before that call are collected as the test's own
assertions. The runner cannot pass the test unless the callback runs and
reaches `d()`, and an assertion before it either holds or throws, so a
changed value that reaches the callback must hold up against it. `d` must
be named exactly once in the whole test body, inside that callback, so no
other path (a second `d()`, a sibling callback, a branch) settles the test.
Refused,
collecting nothing: a test callback without a parameter; a callback that
never calls `d()`, calls it with arguments, or calls it behind an `if`,
`try`, loop, `return` or `throw`; an assertion after `d()`; a callback
parameter or declaration named `d`; an `async` or generator callback.

**Rule 10. An expectation that pins the unchanged value at the boundary is a discriminator.**
(Added 2026-10-22.) The boundary witness (RIPR-SPEC-0027) reads the two
branch values of a changed `if (<comparison>) { return A; } return B;` at
the witnessed input: the changed behavior's and the unchanged one's. An
expectation equal to exactly one of them tells the two apart and keeps the
witness. This includes a test that still pins the unchanged value, which
fails against the changed code. An expectation equal to both or to neither
is dead, as before. A test that still pins the unchanged value is a discriminator
because RIPR-SPEC-0245 scores the diff as its own single mutant, and that
test fails against it.

**Rule 11. An edit to a ternary condition's comparison needs a tested input the
two comparisons treat differently.** (Added 2026-10-22, #9437.) When the
changed line is a return-value change and its removed and added text differ
only in one `param <op> <number> ?` condition (`<op>` one of `===`, `!==`,
`==`, `!=`, `<`, `<=`, `>`, `>=`; the operator, the literal, or both change; the
comparison is the whole condition, so it follows `(`, `{`, `,`, `:`, `?`, a
lone `=`, `return` or the start of the line, and ends at a single `?`, and it
is code, not text inside a string or comment), the edit decides the result only
for a value of `param` where the two comparisons disagree. The rule reads every
observed owner call: each related test passes literal arguments, every owner
parameter is never rebound or written (the rule 3 stability check), and the
compared parameter's argument is a plain signed numeric literal. If any
observed value separates the two comparisons, or any call cannot be read (a
variable or expression argument, an omitted argument, a test file that feeds
the owner another way), the ladder result stands. Otherwise an `exposed` ladder
result reads `weakly_exposed`, and the missing line names a whole number where
the comparisons differ. When the RIPR-SPEC-0243 rule 18 unexercised returned-
expression arm demotes first, the ladder limitation carries this rule's
condition and differing value instead of the generic changed-arm note; an
argument only that arm's evaluator can read keeps the generic note. Rule 11
runs after RIPR-SPEC-0248 rule 2 and removes credit only.

Amended 2026-12-09 (#17885): the same reading applies when the changed line
is a return-value or field-construction change and its removed and added
text differ only in one `param <op> <number>` comparison written as a whole
operand, including a ternary condition on a field-construction line. Besides
the starts above, the comparison may follow `&&`, `||` or `[`, but a bare
operand may not open the line (the line above may continue into it with
`base +`), and it ends at `)`, `}`, `]`, `,`, `;`, `:`, `?`, `&&` or `||`
written on the same line (the end of the line does not end it, since the
next line may continue the number with `+ 2`), so nothing that binds tighter
than the comparison sits on either side of it (`return ok && a >= 1;`,
`Boolean(a >= 1)`, `[a >= 1]`, `adult: age >= 18,`). Whatever the comparison
feeds, a call whose argument both comparisons treat alike returns the same
value before and after. The observed-call reading, the fail-open cases and
the missing line are those of the ternary form, except that the missing line
says "comparison" where the ternary form says "condition". An owner with a nested
function still fails open (the rule 3 stability check), so a comparison
inside a callback (`xs.filter((x) => x >= a)`) keeps the ladder result.

Amended 2026-12-25 (#21365): the rule 3 stability check reads a `for` header
by its form. `for (a of xs)` and `for ([a] in o)` assign `a` on each round. A
counted loop that only compares with `a` (`for (let i = 0; i < a; i++)`), and
the side after `of` or `in`, only read it, so a call far from the boundary no
longer keeps `exposed` because such a loop stands above the comparison. An
assignment inside the header (`i++, a = i`) still counts as one.
`for (const x of a)` declares `x` and only reads `a`, so a loop over an empty
argument is known not to run.

Amended 2026-12-12 (#19444): a bare operand may open the changed line when
the lines around it show it is still a whole operand. The line above, read
from the owner's source with a trailing `//` comment removed, must end in
`&&`, `||`, a lone `?`, `(`, `[` or `,` (`return ready &&` above, `a > 60;`
changed). A line above that ends in `+`, `=`, `??`, `return` or anything
else keeps the ladder result. When the comparison runs to the end of the
changed line, the line below must open with `)`, `]`, `}`, `,`, `;`, `:`,
`&&`, `||` or a lone `?`, so the right side cannot continue (`a > 60` above
`+ base`). The reading also fails open when a template literal is open
across the line break, or when the owner's source does not hold the added
line at that position. Everything else is the #17885 reading.

Amended 2026-12-09 (#17885 review): both forms, and every other rule that
reads the observed owner calls (the rounding-mode reading), fail open for an
owner that can run again inside one tested call. That is an owner whose body
names itself, or whose own file calls it from other code (a helper it may
call back through). `canReach(4)` also runs `canReach(2)` and `canReach(0)`,
so the tested arguments are not every value the changed comparison sees. A
cycle through another file is not read.

Amended 2026-12-24 (#17885): either side of the comparison may be a plain
number or a bare name (`v <= t || "no"`, `18 <= a`, `a >= LIMIT`), with a name
on at least one side. A name takes its number from the tested call when it is
an owner parameter. Otherwise it must be an integer `const` declared once at
the top of the owner's module, not redeclared or written in the owner, in a
diff that changes nothing else in the file. An omitted argument (a default
value) or any other name keeps the ladder result. When both sides are names
and only the operator changes, the missing line says how they must relate
(`value` equals `threshold`). The comparison may also follow an arrow's `=>`,
on its line or the line above. A comparison that runs to the end of a line it
does not open (`return ok && a >= 18` without a semicolon) is read when the
line below opens with one of the #19444 closers, or the owner ends there.
Restating one comparison is not such an edit and keeps the ladder result:
its sides swapped (`age >= 18` to `18 <= age`), or its number replaced by a
module constant that holds the same number.

The same amendment covers what every rule that closes the test file accepts:
a `describe` title that is the owner's name, as a string, `owner.name` or
`owner`, is not a reference to the owner. The observed-call reading fails open
when another test of the same file names the owner but is not related to it,
since that test may pass an input through an alias. An inline literal
`it.each` table gives one call per row. A method is read through `C`,
`new C(..)`, or a local that is only `const c = new C(..)` and the receiver of
member reads; any other receiver or a computed member call keeps the ladder
result. Still not read: a comparison on a callback parameter.

**Rule 12. A closure the owner only hands to another call needs a test in
which that call runs it.** (Added 2026-12-09, #18457.) When the innermost
function around the changed line's last character is a closure that opens
on an earlier line inside a function of the owner (not the owner's own body
handed to a wrapper), and the owner only passes it as an argument (inline,
or bound to a `const`/`let` local whose every use in its declaring function
is an argument of a call), an `exposed` ladder result reads `weakly_exposed`.
The missing line names the closure and the callee (a chained or long member
callee by its last member, `.tap`) and says ripr did not establish that the
callee calls it. A closure the owner calls directly, returns, stores, aliases
or immediately invokes, one handed to an always-invoking member callee in
the position it runs (first argument of `map`, `forEach`, `filter`,
`reduce`, `reduceRight`, `some`, `every`, `find`, `findIndex`, `findLast`,
`findLastIndex`, `flatMap`, `sort`, `toSorted`, `catch` and `finally`;
either argument of `then`; second argument of `from`, `replace` and
`replaceAll`) or to `new Promise`, and any file the reader cannot parse or whose analyzed line
text differs from disk, keep the ladder result. A line of a closure or an inner
`function` declaration that no running code of the owner uses reads
`weakly_exposed` as well (#22908): no call of the owner runs it, and the missing
line says so. That is one nothing names, one only its own body names, and one
that only other such functions name. A parameter or variable of the same name in
another function is no use of it. A name in a type (`(add: number) => void`)
binds nothing, and where a block binds the same name, a use in that function may
mean either one. A file that calls `eval` keeps the ladder result. Rule 12 runs after rule 6
(and its #17777 `JSON.parse` catch-arm reading) and before the value-seam
and dropped-term demotions, and removes credit only.

Known limits: the reader does not follow the callee, so a same-file helper
that always calls its argument or a bare imported iterator (`map(xs, f)`)
still demotes (a false gap, never false credit). A computed or call-result
callee (an indexed function value, `getFn()(cb)`) has no name to show, so
the rule does not apply and the ladder result stands.

**Rule 13. An effect on one member of the owner's result needs a test that
reads that member.** (Added 2026-12-25, #20694.) An `exposed` ladder result
reads `weakly_exposed` when the owner's file proves that the changed line can
only show in one of three places:

- a closure the owner does nothing with except return it under a key;
- one owner-local array, `Map`, `Set` or React `useState` value that the
  changed statement writes (a mutator call or the state setter, its value
  dropped), and that the owner does nothing with except return it under a key,
  directly or inside a returned closure;
- for a deleted line only, the callback handed to Vue's `onBeforeUnmount`,
  `onUnmounted`, `onScopeDispose` or `onDeactivated`.

and every related test that holds an exact, mock or snapshot assertion leaves
that place alone. For the first two, the test reads the owner's result only
through named members and names none of those keys. For the third, the test
file has no assertion after an unmount and no other way to take a component
away. The missing line names the closure, the member or the hook.

A React state write also renders again. The rule applies to one only when the
hook itself cannot tell (no ref or other mutable value read during render, no
effect without a dependency list or listing the state, no hook the reader does
not know) and the test neither counts renders nor reads the console.

The rule fails open. A result that is spread, passed on, compared whole or
read by a computed key, a member the owner reads itself, an alias, a mutator
whose value is used, a helper imported by the test from another project file,
a setup hook that names the owner, and a file the reader cannot parse or whose
line differs from disk all keep the ladder result. Rule 13 runs after rule 12
and removes credit only.

Known limits: a state value handed to another project hook
(`useInterval(cb, running ? 1000 : null)`) and a callback handed to an unknown
function (`register(cb)`) still read as before, because the effect may flow
back into an asserted member.

**Rule 13b. A write to an owner-local Vue ref needs a later read.** (Added
2026-12-25, #21299.) Naming the member is not enough when the write runs only
through a returned function: `toggle(); expect(query.value).toBe('true')`
beside `expect(useSidebar().sidebar.value).toBe(true)` passes with
`sidebar.value = value` deleted from `toggle`. An `exposed` ladder result reads
`weakly_exposed` when the changed statement assigns a plain value to
`name.value` (literals, names, other refs of the owner, and operators on them;
not a member of anything else, which may throw) and all of this holds:

- `name` is `ref(literal)` or `shallowRef(literal)` in the owner's body, or a
  `computed({ get, set })` whose setter only assigns such refs;
- the owner uses the ref, and every closure and `computed` that reads it, only
  as `.value`, as a call, or as a key of its one returned object;
- the changed line is one whole statement of a block. A line the edit replaced
  or deleted meets these conditions in the file before the edit too, where the
  same members run the write and show the ref;
- no function that runs the write mentions any of them after it, in a nested
  function, or in a loop;
- no function that runs the write runs it a first time before that;
- every test of every related file, whatever it asserts with, uses the result's
  members only as `.value` or a call, all at the level of the test
  body, and after the first call that runs the write uses no member that shows
  the ref. Before that call it uses no member that may read the ref later: an
  async function, or one that names the ref in a nested function;
- those files name the owner only in their imports and in tests ripr lists
  (`test.skipIf(..)(..)` is not one), import nothing else from the project (not
  even `import './more'`), load no module while they run, and mock no Vue module;
- no other test file, story with a `play`, or setup file (`setup` in its name, or
  under `setupFiles`) loads the owner's module or code that names the
  owner, through any chain of imports, or loads a computed path.
  `import.meta.glob` loads the folder its pattern names, `import(row.path)` the
  relative paths that the file lists under `path:`, and `vue-router/auto-routes`
  every page. `.vue` and `.svelte` files are read as text. An import that does
  not resolve (`@/help`, `src/help`, `@app/help`) is followed to every module
  whose path ends that way. When there is none, or a bundler config names the
  import, the ladder result stands unless the import is type-only, an asset, a
  Node built-in, a test library, or a package that a `package.json` above the
  importer declares and no `package.json` of the workspace names. In a file whose
  project names `nuxt`, `wxt`, `auto-import` or `vue-components` in its manifest, Nuxt
  or Vite config, a name counts as an import of each module that exports it; a
  tag, in any spelling, of each component whose own name it ends with;
  `NuxtPage` and `RouterView` of every page, `NuxtLayout` of every layout, and
  `$name` of every plugin. A Pug template there keeps the ladder result.
  A related file's own use of such a name, but for the owner's, counts too;
- the owner's file holds no in-source tests (`import.meta.vitest`).

A returned function shows the ref unless all it does with it is `=` to
`name.value`: a second call of `toggle` counts as a later read, because it may
start from the written value, and a call of `close` that sets `false` does not.
A function that only calls such functions shows nothing either.
A member that reads the ref on one side of the edit alone (`= true` made
`= !name.value`) shows it too.
A `computed` shows the ref only when its getter reads it, or its setter to what
writes the `computed`.
The owner may be a static method that the tests call as `Class.method(..)`
(#22351), unless its class has a decorator, a static block or a static field
that uses `this` or `super`, its file names the class other than to declare or
export it, the edit gives the class another name, or a module its file loads may
load that file back. Rule 13 itself
does not read methods.
The advice names the ref when it is returned, else a `computed`, else a
function that returns a value read from the ref and writes none of them; with none of these the ladder
result stands. The call it names is the function that holds the write when that
one is returned. The advice asks for a state that the write changes, since a
write of the value the ref already holds shows nothing. An assertion a runner
setup file makes is not seen. The rule fails open: a watcher, an alias, a
`ref(argument)`, a write whose value calls something, a member used inside a
callback, and a helper all keep the ladder result.

**Rule 14. A callback's lines are not the owner's own, and a callback the
tests never run keeps no `exposed` reading.** (Added 2026-12-24, #20152.) A
changed line whose first character is inside a function nested in the owner,
and whose last character is inside that function's body, is not the owner's
own line. Its `return` does not run unconditionally, so no rule that credits
an unconditional return (rules 10 and 11, the `toBeCloseTo` pin, the default
value witness, the dropped-term and dropped-operand witnesses) may use it
unless a tested call is shown to run it: the function is invoked in place as
the owner's whole returned expression, or it is the callback of a `.map`,
`.flatMap`, `.reduce` or `.reduceRight` call that is that expression, its
parameters shadow none of the owner's, it returns first, and the call's
literal arguments give the receiver enough elements.

An `exposed` ladder result reads `weakly_exposed`, with a missing line that
says the related tests never run the callback, when either:

- the callback belongs to the `.map` call the owner returns, and every strong
  assertion deeply compares one whole owner call with `[]` (when those tests
  also hold a looser assertion, which may run the callback, the missing line
  says only that no exact assertion runs the changed line and asks to make
  the looser check exact); or
- every related test call leaves the receiver too short: empty, or below two
  elements for `sort`, `toSorted` and `reduce` without an initial value.

Such a finding names no missing value and no assertion shape: a shape copied
from a tested call would not run the callback either.

The receiver is followed from a literal, or from a parameter the owner binds
and reads nowhere else, through `.split("..")`, `.filter(..)`, `.map(..)`,
`.flatMap(..)`, `.sort`, `.toSorted`, `.reverse`, `.toReversed` and
`.slice()`. Anything else is unknown. Rule 14 runs first after the ladder and
only removes credit.

Known limits: an unknown receiver (a local variable, an object member, a
non-literal argument, a predicate filter on a non-empty array) keeps the
ladder result unless the `[]` reading applies, and so does a closure that is
returned, stored or handed to a callee other than an array method (rule 12
reads the latter).

### Decisions

The owner delegated these choices on 2026-10-04 ("make reasonable
documented decisions and proceed"). Each records the adopted option, why,
and the rejected alternative.

1. **Copy-for-identity (rule 1).** Adopted: demote unless an identity
   matcher observes the owner call's result directly. Rejected: any
   identity matcher in the test, which keeps credit for
   `expect(ready(cfg).ok).toBe(true)`, an assertion that cannot see the
   copy.
2. **Nested callbacks (rule 2).** Adopted: the three forms whose callback
   provably runs before the test settles. Rejected: collect every nested
   callback, which would credit assertions in `setTimeout`, unawaited
   promises and callbacks that may never run.
3. **`.then` parameter.** Adopted: substitute `(p)`, so the observation
   guard and boundary witness read the owner call that produces the
   value. Rejected: treat the parameter as an opaque local, which fails
   the observation guard for the most common promise test shape.
4. **Snapshots and mock matchers (RIPR-SPEC-0243 decisions 1 and 11).**
   Not changed here. Seven corpus cases (`toMatchSnapshot`,
   `toMatchInlineSnapshot`, `toHaveBeenCalledWith`) stay false actionable
   until a follow-up decides whether an inline snapshot with a literal body
   and a `toHaveBeenCalledWith` whose arguments are all literals read
   strong. Recorded on #6654.
5. **Legacy `node:assert` `equal` / `deepEqual` and `t.assert.*`.** Not
   changed here. Three corpus cases stay false actionable until a
   follow-up decides whether a literal expected value makes loose equality
   exact. Recorded on #6654.
6. **Spread override (rule 3, 2026-10-14).** Adopted: demote when calls
   are observed and none passes an input shown to lack the field,
   including when an input cannot be read, matching RIPR-SPEC-0248 rule 1.
   With no observed call the ladder stands, so a test that only asserts a
   member (`expect(ready(cfg).ok).toBe(true)`) keeps its credit, even when
   its input already carries the field: that case remains a known false
   `exposed`. The input read is textual and fails closed: any use of the
   bound name beyond a read or a whole owner, `expect` or matcher argument
   makes the input unreadable (`weakly_exposed`), and so does an input it
   cannot read, such as an escaped string or `undefined`. Both remove
   credit, never add it. A member pin that continues past the key
   (`owner(cfg).k ?? true`) is no witness, since it can pass on both
   versions. Member pins through a local (`const r = owner(cfg);
   expect(r.ok)`) and `toHaveProperty` / `toMatchObject` assertions are
   not read as witnesses either, so an input they would separate can still
   be demoted. Rejected:
   leave example 3 at `exposed`, which credits a test that passes on both
   versions; and demote every dropped override, which would remove credit
   from tests whose input lacks the field.

7. **Refused callback assertion (rule 4, 2026-10-21).** Adopted: read
   `static_unknown` only for the two refused shapes. A blanket demotion of
   every `assertion_like_present_but_unresolved` test was tried and moved
   three true-gap corpus rows to `limited`. The textual span match errs
   toward abstaining, never toward credit. Rejected: crediting the shapes,
   which rule 2 refuses on purpose. Recorded on #9290.

8. **Fallback operand (rule 5, 2026-10-22).** Adopted: demote only when
   every observed input is readable and none reaches the changed operand
   with a differing value; anything unreadable fails open. Rejected: also
   reading `||` chains, whose falsy semantics need a separate input model.
   Recorded on #9437.

9. **Hook-set state (rule 7, 2026-10-22).** Adopted: abstain
   (`static_unknown`, `gap_evidence_unresolved`) when a synchronous mocha
   setup hook calls the owner and no candidate witnesses the changed sink;
   credit nothing. An independent review of a credit design (a new
   non-oracle relation, a state fact on the owner module and an evaluator
   of the old and new writes) found it over-built for one row and open on
   getter identity, hook exclusivity, unconditional execution and JavaScript
   evaluator divergence. Rejected for now: crediting the reading test, which
   stays gated on a second real mocha-hook corpus row. Recorded on #9496.

   Re-decided 2026-10-26 with the second real row in hand
   (`mocha-nested-context-added-price`, beside
   `mocha-before-hook-trimmed-name`; recorded on #9496 and #9619). Both rows
   need the same evaluator: the hook's call arguments, the owner's write,
   the accessor the test reads, and proof that the hook runs once before the
   test and that no earlier test changed the shared state. That is
   RIPR-SPEC-0243's evaluator extended to class and module state, and it
   fails open on getter identity, hook exclusivity and JavaScript
   divergence, which is the actionability risk this spec exists to avoid.
   Adopted: keep rule 7 as the whole behavior and document both rows as
   limited by design; their ideal verdict stays `credited` and the accepted
   verdict stays `limited`, so the corpus keeps measuring the gap. Rejected:
   a narrow carve-out for a hook-built receiver with literal arguments,
   because the second row's receiver is built by one hook and fed by another,
   and no provable subset covered both rows. Revisit with a fixture-backed
   state evaluator under its own spec.

10. **Condition comparison (rule 11, 2026-10-22).** Adopted: demote only when
    every observed argument is a numeric literal that both comparisons treat
    alike; anything unreadable fails open. Limited to a bare `param <op> number`
    condition so no other operand can change the answer. Rejected: also
    reading predicate-family changes, whose boundary evidence the RIPR-SPEC-0027
    witness already owns. Recorded on #9437.

## Required Evidence

- Rules 1 and 3 move no finding to a stronger class.
- Rule 2 moves a finding to a stronger class only through an assertion it
  collects, and each collected assertion keeps its original line.
- On the TypeScript verdict corpus, false verdicts fall from 21/101 to
  17/101 and no case regresses.

## Non-Goals

- No collection of assertions in other nested callbacks (`setTimeout`,
  `waitFor`, `act`, a `.then` that floats, a `forEach` over a variable),
  or in the refused forms rule 2 lists (an `async` or generator callback,
  a multi-line cell or receiver, an earlier promise step, a subtest
  without a literal name or on another receiver).
- No type reasoning about `.then`. A receiver whose own `then` never calls
  its callback (a hand-written thenable) is read as a promise. The same
  receiver already credits `expect(await p).toBe(...)`, so rule 2 adds no
  new false-credit path.
- No change to snapshot, mock-matcher or legacy-assert strengths.
- No identity reasoning beyond the four copy forms of rule 1.

## Acceptance Examples

1. `return cfg` becomes `return { ...cfg }`, test
   `expect(ready(cfg)).toEqual(cfg)`: `weakly_exposed`.
2. The same change, test `expect(ready(cfg)).toBe(cfg)`: `exposed`.
3. `return { ...cfg, ok: true }` becomes `return { ...cfg }`, test
   `const cfg = { name: "bo", ok: true }; expect(markOk(cfg)).toEqual(cfg)`:
   rule 1 does not apply; rule 3 reads `weakly_exposed` (it read `exposed`
   before rule 3).
4. `[150, 200].forEach((v) => { expect(price(v)).toBe(140); })`: two
   assertions, observing `price(150)` and `price(200)`.
5. `cases.forEach(...)`, `[].forEach(...)`, or `[150, n].forEach(...)`
   where `n` is a `let`, a non-literal, or not declared before the call at
   the test's top level: no assertion. With `const n = 200;` earlier at the
   top level, `[150, n].forEach(...)` reads two assertions, observing
   `price(150)` and `price(200)`.
6. `return total([10, 20]).then((sum) => { expect(sum).toBe(30); })`: one
   assertion observing `(total([10, 20]))`.
7. `total([10, 20]).then(...)` as a bare statement, with a rejection
   handler, after another `.then` step, or with a body that re-declares a
   receiver name: no assertion; the finding reads `static_unknown` when
   the body holds an `expect(` (rule 4).
8. `await t.test("x", () => { assert.strictEqual(memberPrice(30), 25); })`:
   one assertion, also with `{ timeout: 50 }` options; without `await`, on
   another object, or with `{ skip: true }` or `{ todo: true }`, none.
9. `[150].forEach(async (v) => { await tick(); expect(price(v)).toBe(140); })`
   or `[150].forEach((v) => { return load(v).then(...); })`: no assertion;
   the first reads `static_unknown` (rule 4).
10. `return cfg` becomes `return { ...cfg }`, test
    `expect(ready(cfg).ok).toBe(true); expect(ready(cfg)).toEqual(cfg)`:
    `weakly_exposed`. So too with `ready(cfg)["ok"]`, `ready(cfg)?.ok`, or
    `expect(ready(cfg)).toBe(null)` in place of the member pin.
11. `return cfg` becomes `return { ...cfg }`, test registers
    `expect.extend({ toBeSame(r, e) { return { pass: r === e }; } })` and
    asserts `expect(ready(cfg)).toBeSame(cfg)`: `exposed`. The same change
    with `toEqual`, with `pass: r == e`, with `toBeSame(null)`, or with a
    comment between `expect` and `.extend`, stays `weakly_exposed`.
12. As example 3 with `cfg = { name: "bo", ok: false }`, or
    `expect(ready({ name: "bo" })).toEqual({ name: "bo", ok: true })`:
    `exposed`. With one input carrying `ok: true` and another `ok: false`:
    `exposed`.
13. As example 3 with `const cfg = load()` or `const cfg = { ...base }`:
    `weakly_exposed`. Dropping two fields (`{ ...cfg, ok: true, extra: 1 }`
    to `{ ...cfg }`) is not rule 3.
14. As example 3 with `const cfg: Settings = { name: "bo" }`, or with a
    second assertion `expect(markOk({ name: "bo" }).ok).toBe(true)`:
    `exposed`. With `cfg.ok = false` written after the binding,
    `withOk(cfg)`, or a pin `markOk({ name: "bo" }).ok ?? true`:
    `weakly_exposed`. With an owner that runs `cfg.ok = false` or
    `normalize(cfg)` before the return: the ladder result, `exposed`.

15. `catch { return fallback; }` becomes `catch { return fallback + 1; }`,
    test `expect(load(async () => 42, 0)).resolves.toBe(42)`:
    `weakly_exposed`. With a test whose reader throws or rejects
    (`throw new Error(...)`, `Promise.reject(...)`): `exposed`. An edit
    outside the `catch` arm: the ladder result.
16. A mocha file importing `chai`, `before(() => { register("  alpha "); })`
    in the `describe`, the owner `register` with the change `names.push(name.trim())`
    to `names.push(name)`, tests `expect(registered()).to.deep.equal(["alpha"])`
    and `expect(register("beta")).to.equal(2)`: `static_unknown` with stop
    reason `gap_evidence_unresolved`. Without the hook, with the hook in a
    sibling `describe`, `async`, taking `done`, calling another function,
    naming `register` only in a comment or string, or in a file that imports
    `vitest` or uses `jest.`: `weakly_exposed`.
17. `it("x", (done) => { load((value) => { expect(value).toBe(3); done(); }); })`
    with `load` calling `done(3)` changed to `done(4)`: one assertion,
    observing `value`; the finding reads `exposed`. Without the `done`
    parameter, with `done(value)`, with the assertion after `done()` or
    behind an `if`, or with an `async` callback: no assertion.
18. `if (weightGrams <= 500) { return 399; } return 899;` changed to
    `<`, test `expect(shippingCents(500)).to.equal(399)`: the test pins the
    unchanged value at the boundary input, so it keeps the witness and the
    finding reads `exposed`. `.to.equal(500)`, equal to neither value, stays
    `weakly_exposed`.

19. `return \`${n} item${n === 1 ? "" : "s"}\`` becomes `n <= 1`, tests
    `expect(plural(1)).toBe("1 item")` and `expect(plural(3)).toBe("3 items")`:
    `weakly_exposed`. Adding `expect(plural(0)).toBe("0 items")`: `exposed`.
    An argument the RIPR-SPEC-0243 rule 18 evaluator cannot read (a variable,
    a missing argument): `exposed`; one only that evaluator can read
    (`1 + 1`) reads `weakly_exposed` with the generic unexercised-arm note.
20. `const add = (x) => { sum = sum + x; }; each(xs, add); return sum;`
    with `sum = sum + x` changed, test `expect(total([1, 2])).toBe(3)`:
    `weakly_exposed`, naming `each`. The same closure inline in `each(...)`
    or as a `function` expression: `weakly_exposed`. Called as `add(x)`,
    also called once before `each(xs, add)`, handed to `xs.forEach`,
    `xs.map`, `Array.from`, or `new Promise`, or with the change on the line
    that opens the closure: `exposed`. Passed as `map`'s `thisArg`
    (`xs.map((x) => x, add)`): `weakly_exposed`.
21. A hook returns `{ count, locked, bump }` and `bump` calls
    `setLocked(true)` and `setCount(count + 1)`. Deleting `setLocked(true)`
    with test `result.current.bump(); expect(result.current.count).toBe(1)`:
    `weakly_exposed`, naming `locked`. The same with
    `expect(result.current.locked).toBe(true)`, or with an effect that lists
    `locked`: `exposed`.

## Test Mapping

- `crates/ripr/src/analysis/language/typescript/tests/nested_callback_tests.rs`
  pins examples 1 to 14 and 17; `spread_override_guard.rs` unit tests pin the
  rule 3 shape, input reads and member-write detection.
- `fixtures/typescript-verdict-corpus` pins the four Problem rows; cases
  `jest-spec0246-ex07-then-rejection-handler` and
  `jest-spec0246-ex09-async-foreach` pin rule 4 (`limited`). The unit test
  `refused_nested_callback_assertion_reads_static_unknown` pins both shapes
  and a shadowed-`expect` negative.
- Cases `mocha-done-callback-value`
  (example 17) and `mocha-nested-describe-boundary` (example 18) pin rules 9
  and 10; `expected_side_is_live_credits_an_expectation_pinning_the_unchanged_value`
  pins rule 10's dead-expectation negatives.
- `crates/ripr/src/analysis/language/typescript/tests/catch_arm_tests.rs` and
  `catch_arm_guard.rs` unit tests pin rule 6 (example 15); corpus case
  `shape-async-catch-fallback-unexercised` pins the row.
- `crates/ripr/src/analysis/language/typescript/tests/mocha_hook_owner_tests.rs`
  pins rule 7 (example 16); corpus case `mocha-before-hook-trimmed-name`
  pins the row.
- `crates/ripr/src/analysis/language/typescript/tests/comparison_edit_tests.rs`
  pins rule 11 (example 19): the reader's shapes and refusals and the
  classifier verdicts; corpus case `shape-template-plural-boundary` pins the
  row.
- `crates/ripr/tests/typescript_operand_comparison_far_input.rs` pins the
  rule 11 operand amendment through the built binary; fixture
  `typescript_field_comparison_far_input` and its honesty-corpus case pin
  the field form. `typescript_parameter_comparison_far_input` and
  `typescript_parameter_comparison_at_boundary`, each with its honesty-corpus
  case, pin the two-parameter form in a suite titled with the owner's name.
- `crates/ripr/src/analysis/language/typescript/tests/passed_closure_tests.rs`
  pins rule 12 (example 20): the classifier verdicts, the reader's callee
  naming, the stale-line refusal and the wrapper-owner refusal.
- `crates/ripr/tests/typescript_returned_member_effect.rs` pins rule 13
  (example 21) through the built binary, with the shapes that must keep
  credit; fixtures `typescript_returned_member_unread` and
  `typescript_returned_member_read` and their honesty-corpus cases pin the
  pair.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `ts_apply_post_ladder_rules`, `ts_identity_copy_subject`,
  `ts_test_pins_identity` (rule 1; reads
  `TypeScriptAssertion::compares_reference_identity`).
- `crates/ripr/src/analysis/language/typescript/types.rs`:
  `compares_reference_identity` on the assertion.
- `crates/ripr/src/analysis/language/typescript/oracle.rs`:
  `expect_assertion_from_expression` sets the property for a credited
  RIPR-SPEC-0262 matcher; `collect_nested_callback_assertions` (rule 2).
- `crates/ripr/src/analysis/language/typescript/spread_override_guard.rs`:
  `SpreadOverride`, `ts_test_local_object`; `dropped_term_guard.rs`:
  `ts_members_written`; `classifier.rs`: `ts_spread_override_unseen`,
  `ts_owner_call_member_arguments` (rule 3).
- `crates/ripr/src/analysis/language/typescript/oracle.rs`:
  `collect_done_callback_assertions` (rule 9); `classifier.rs`:
  `expected_side_is_live` (rule 10).
- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `unresolved_assertions_only`, `body_asserts_in_unmodeled_callback` (rule 4).
- `crates/ripr/src/analysis/language/typescript/catch_arm_guard.rs`,
  `classifier.rs`: `ts_catch_arm_unreached` (rule 6).
- `crates/ripr/src/analysis/language/typescript/loop_count_guard.rs`,
  `loop_count_credit.rs`, `classifier.rs`: `ts_loop_count_unmodeled` and
  the bounded count witness (rule 8).
- `crates/ripr/src/analysis/language/typescript/comparison_edit_guard.rs`,
  `rounding_mode_guard.rs`: `observed_numeric_calls`; `classifier.rs`: the
  rule 11 hook in `ts_apply_post_ladder_rules`.
- `crates/ripr/src/analysis/language/typescript/passed_closure_guard.rs`:
  `changed_line_in_passed_closure`; `classifier.rs`: `ts_passed_closure`
  (rule 12).
- `crates/ripr/src/analysis/language/typescript/returned_member_effect.rs`:
  `effect_scopes`, `tested_members`, `may_observe_teardown`; `classifier.rs`:
  `ts_unread_returned_member` (rule 13).
- `crates/ripr/src/analysis/language/typescript/table_rows.rs`:
  `callback_case_assertions`, shared with RIPR-SPEC-0243 rule 11.
- `crates/ripr/src/analysis/language/typescript/literal_matcher_guard.rs`:
  `LooseLiteralConst::row_cell` (rule 2, a `forEach` element naming a
  literal `const`).
- `crates/ripr/src/analysis/language/typescript/hook_owner_guard.rs`,
  `tests_extract.rs`: `collect_mocha_setup_hooks`, `file_has_mocha_provenance`
  (`TypeScriptTest::setup_hook_bodies`); `classifier.rs`: `hook_owner_unknown`
  (rule 7).

## Metrics

- `typescript_corpus_amendment_mismatch`: acceptance examples whose
  observed reading differs from this spec. Target: zero.

### Query getter string inputs (#13726)

A getter that builds native `URLSearchParams` from a receiver field may append
array items individually and serialize other non-string values. Replacing only
its `typeof value === "string"` selector with `true` reads `infection_unknown`
when the related tests show literal construction and direct property assertions,
and the simple string entries observed on the receiver account for the complete
expected query string. The constructor's runtime values at the type check
remain unresolved. RIPR does not infer a stable map or an untaken branch from
field types, a partial matcher or the relative position of two assertions.

The bounded reader examines the complete callback. It accepts an additional
equality between a zero-argument instance call and a property of the same
receiver only when the unique class method simply returns that property.
An opaque, replaced or decorated method keeps the previous verdict.
A computed access, a write,
an accessor, an unrecognized observer or setup, and the opposite mutation keep
their earlier verdicts. An additional test that assigns an object value and
checks its serialized form also preserves the existing exposure.
