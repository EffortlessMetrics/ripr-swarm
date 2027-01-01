# RIPR-SPEC-0097: TypeScript toThrow Exact-Payload Oracle Upgrade

Status: accepted

## Problem

`toThrow('message')`, `toThrow({ code: 'X' })`, and `toThrow(ErrorClass)` all
assert the EXACT thrown error -- they discriminate the changed error variant.
Before this spec, ripr treated every `toThrow` form as a broad/smoke oracle
(`BroadError` / weak strength) regardless of whether a payload was present. A
test with `expect(() => fn()).toThrow('exact message')` was indistinguishable
from a bare `expect(() => fn()).toThrow()`, so a real discriminating test kept
a finding at `weakly_exposed` instead of promoting it to `exposed`.

This is a honesty gap: the upgrade from `weakly_exposed` to `exposed` is
HONESTY-SAFE because it only credits syntax-visible, in-source, exact payloads.
No runtime inference, no type inference, no behavior assumption.

## Behavior

### Exact-payload forms that upgrade to ExactErrorVariant / Strong

When a `toThrow` or `toThrowError` call carries exactly ONE argument and that
argument is a concrete, statically-resolvable payload, the oracle MUST be
classified as `ExactErrorVariant` / `Strong`:

**String literal**: `expect(() => fn()).toThrow("exact message")`

The argument is an `Argument::StringLiteral`. Record the string text as
`oracle_payload`. No dynamic evaluation, no variable resolution.

**All-literal object**: `expect(() => fn()).toThrow({ code: "ENOENT", message: "not found" })`

The argument is an `Argument::ObjectExpression` where EVERY property:
- has a static (non-computed) key,
- has no shorthand binding (`{ code }` is REJECTED -- fail-closed),
- has no spread element,
- has a value that is one of: string literal, number literal, boolean
  literal, or null literal.

**PascalCase constructor reference**: `expect(() => fn()).toThrow(TypeError)`

The argument is any expression that:
- parses as a safe JavaScript member path (identifier or dotted path, no
  computed access, no call expressions),
- and whose FIRST segment starts with an ASCII uppercase letter.

The uppercase-first gate is the fail-closed guard that prevents promoting
`.toThrow(message)` (a camelCase variable reference) to ExactErrorVariant.
We cannot distinguish class references from variable references via AST
alone; PascalCase is the conventional signal for error class names.

### Async variants (`rejects`)

The same three-form upgrade applies to `await expect(...).rejects.toThrow(arg)`
and `await expect(...).rejects.toThrowError(arg)`.

### Fail-closed cases that MUST stay BroadError / Weak

- Bare `.toThrow()` or `.toThrowError()` (no argument): stays `BroadError` / weak.
- `.toThrow(dynamicVar)` where `dynamicVar` is a camelCase identifier:
  stays `BroadError` / weak (cannot confirm it is a class, not a variable).
- `.toThrow({ code })` (shorthand property -- value not a literal):
  stays `BroadError` / weak.
- `.toThrow(someCall())` or any call-expression argument: stays `BroadError` / weak.
- `.toThrow(someVar ?? fallback)` or any composite expression: stays `BroadError` / weak.

### TypeScriptErrorPayloadKind variants added

- `ThrowsLiteral` (already existed): `.toThrow("string")`.
- `ThrowsObject` (new): `.toThrow({ key: "value" })` with all-literal properties.
- `ThrowsClass` (new): `.toThrow(PascalCaseRef)`.
- `RejectsThrowLiteral` (already existed): `.rejects.toThrow("string")`.
- `RejectsThrowObject` (new): `.rejects.toThrow({ key: "value" })`.
- `RejectsThrowClass` (new): `.rejects.toThrow(PascalCaseRef)`.

### Support tier

TS stays PREVIEW-tier (advisory). This spec changes the exposure CLASS
within preview (`weakly_exposed` â†’ `exposed` when an exact `toThrow` payload
is present) but does NOT change the support tier or emit actionable repair
packets.

## Required Evidence

- Fixture `typescript_tothrow_exact_oracle`: owner changed, tests use all
  three exact-payload forms â†’ must produce `exposed`,
  `oracle_kind: exact_error_variant`.
- Fixture `typescript_broad_tothrow` (existing control): bare `.toThrow()`
  â†’ must stay `weakly_exposed` (BroadError / weak). Must NOT flip to exposed.
- Unit tests:
  - `extract_tests_maps_object_tothrow_to_exact_error_variant_oracle`
  - `extract_tests_maps_class_tothrow_to_exact_error_variant_oracle`
  - `extract_tests_maps_dotted_class_tothrow_to_exact_error_variant_oracle`
  - `extract_tests_keeps_lowercase_ident_tothrow_broad` (fail-closed control)
  - `extract_tests_keeps_dynamic_object_tothrow_broad` (fail-closed control)
  - `extract_tests_maps_class_rejects_tothrow_to_exact_error_variant_oracle`
  - `extract_tests_maps_object_rejects_tothrow_to_exact_error_variant_oracle`

## Non-Goals

- Upgrading `.toThrow(dynamicExpression)` or a template-literal argument
  with a `${...}` substitution, a backslash or a line break. A template
  with none of them is exactly a string and reads as one (#18987,
  RIPR-SPEC-0243 rule 3).
- Type inference to distinguish class references from variable references.
- Runtime validation of whether the exact payload matches the actual thrown error.
- Emitting actionable repair packets from TypeScript preview findings
  (TS stays advisory-only, no repair packet regardless of oracle strength).
- Changing the TypeScript support tier (stays PREVIEW, advisory).
- Adding a JSON schema version bump (no new output fields; `exact_error_variant`
  is an existing `OracleKind` value).

## Honesty Bar

The upgrade is ONLY safe for in-source, syntax-visible exact payloads. The
three fail-closed gates (bare toThrow, camelCase identifier, shorthand object
property) ensure we never upgrade a case where the test does not visibly
specify the exact error variant.

## Acceptance Examples

1. Exact string payload (must produce exposed):

   ```
   owner:          parseUser in src/parser.ts, changes error-path condition
   test:           expect(() => parseUser("")).toThrow("empty user")

   Before spec:    weakly_exposed, BroadError / weak oracle
   After spec:     exposed, ExactErrorVariant / strong oracle,
                   oracle_payload: "empty user"
   ```

2. Exact object payload (must produce exposed):

   ```
   owner:          parseUser in src/parser.ts
   test:           expect(() => parseUser("")).toThrow({ code: "EMPTY_INPUT" })

   After spec:     exposed, ExactErrorVariant / strong oracle,
                   oracle_payload: { code: "EMPTY_INPUT" }
   ```

3. PascalCase class reference (must produce exposed):

   ```
   owner:          parseUser in src/parser.ts
   test:           expect(() => parseUser("")).toThrow(ParseError)

   After spec:     exposed, ExactErrorVariant / strong oracle,
                   oracle_payload: ParseError
   ```

4. Bare toThrow control (must stay weakly_exposed):

   ```
   owner:          parseUser in src/parser.ts
   test:           expect(() => parseUser("")).toThrow()

   After spec:     weakly_exposed, BroadError / weak oracle (unchanged)
   ```

5. camelCase identifier control (must stay weakly_exposed):

   ```
   owner:          parseUser in src/parser.ts
   test:           expect(() => parseUser("")).toThrow(message)

   After spec:     weakly_exposed, BroadError / weak oracle (unchanged)
                   (cannot confirm `message` is a class, not a variable)
   ```

## Test Mapping

- `fixtures/typescript_tothrow_exact_oracle/` â€” golden fixture proving all three
  exact-payload forms produce `exposed` with `oracle_kind: exact_error_variant`.
- `fixtures/typescript_broad_tothrow/` â€” existing golden control: bare `.toThrow()`
  must stay `weakly_exposed` after this spec (classification must not change).
- `crates/ripr/src/analysis/language/typescript/tests.rs`:
  - `extract_tests_maps_object_tothrow_to_exact_error_variant_oracle`
  - `extract_tests_maps_class_tothrow_to_exact_error_variant_oracle`
  - `extract_tests_maps_dotted_class_tothrow_to_exact_error_variant_oracle`
  - `extract_tests_keeps_lowercase_ident_tothrow_broad` (fail-closed control)
  - `extract_tests_keeps_dynamic_object_tothrow_broad` (fail-closed control)
  - `extract_tests_maps_class_rejects_tothrow_to_exact_error_variant_oracle`
  - `extract_tests_maps_object_rejects_tothrow_to_exact_error_variant_oracle`

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/types.rs`:
  - `TypeScriptErrorPayloadKind::ThrowsObject` (new variant)
  - `TypeScriptErrorPayloadKind::ThrowsClass` (new variant)
  - `TypeScriptErrorPayloadKind::RejectsThrowObject` (new variant)
  - `TypeScriptErrorPayloadKind::RejectsThrowClass` (new variant)
  - `TypeScriptErrorPayload::oracle_text()` updated to cover all variants.
- `crates/ripr/src/analysis/language/typescript/oracle.rs`:
  - `safe_error_class_payload_text()` â€” new helper: extracts PascalCase member
    path from an identifier/dotted-member argument; returns `None` for camelCase
    (fail-closed).
  - `error_payload_from_assertion()` â€” expanded: tries string literal, then
    all-literal object, then PascalCase class ref (in that priority order)
    for both sync `toThrow` and async `.rejects.toThrow`.

## Later Amendment

RIPR-SPEC-0243 rule 4 (2026-10-04) adds two exceptions to this spec's
reading. A payload whose whole text is `Error` stays BroadError / Weak,
because every thrown error is an `Error`, unless the old side throws a
primitive literal (`globalThis.Error` already stays BroadError under the
uppercase-first gate). On a message-only change, where the changed line
is a `throw` or `Promise.reject(...)` and every differing token lies
inside a string literal of the thrown or rejected message argument, a PascalCase class payload reads
BroadError / Weak, and a string payload reads ExactErrorVariant only
when it is not a substring of the old message (adjacent `+` literals
joined; a non-literal operand reads BroadError). Both otherwise pass on
the old and new versions. On any other change, including this spec's
fixture `typescript_tothrow_exact_oracle` (a condition change), every
payload keeps this spec's reading.

### Throw test at the exact boundary input (2026-11-08, #13601)

A bare or class-named `toThrow` / `toThrowError` still reads BroadError /
Weak as an oracle. On a Predicate seam whose changed line is one
`if (<one comparison>) throw ...` line, a positive `toThrow` /
`toThrowError` (or `rejects.toThrow`) on a call to the owner with only
scalar literal arguments is credited as the check for that call, so the
usual boundary witness decides whether the literal equals the missing
boundary. A throw test at another input credits nothing. The credit needs
all of these:

- the owner is a function or arrow function with exactly one `throw` and no
  other syntactically visible failure route: any `Promise.`, `new Promise`,
  `reject`, `await`, `yield`, `.then(` or `.catch(` in the masked owner text
  declines (a failure inside a called helper stays invisible and keeps the
  weak reading);
- the condition compares an owner parameter with a numeric literal, and the
  call's argument for that parameter equals that literal, so a throw test at
  another input is neither exposed nor projected as a strong related test;
- the condition has no `&&`, `||` or `??`;
- the matcher has no argument, or its one argument is the class the line
  throws, written as a bare identifier (`toThrow(RangeError)` for
  `throw new RangeError(...)`); a message string, pattern or other class
  is not credited;
- the observed value is a callback `() => owner(...)` or, for
  `rejects.toThrow`, the owner call itself, where every `expect(<owner call>)`
  of that call in the test carries its own `.rejects` modifier;
- the test has no negated check (`.not.`) and does not declare its own
  owner name.

Anything else keeps the reading above. Test mapping:
`crates/ripr/src/analysis/language/typescript/throw_boundary_tests.rs`.
Implementation: `throw_boundary_guard.rs` (`ts_throw_boundary_pin_facts`).

### Throw snapshots and a braced boundary guard (#18988)

For a single replacement of `<=` with `<` or `>=` with `>` on the first
statement of a synchronous function or arrow, the positive callback check
above also covers a block containing only the throw. The owner must have
plain parameters, one numeric comparison and no `else`. Other arguments to
the call may be dense arrays of literals. A hole, spread, computed value or
second throw withholds this additional credit.

An explicit Vitest or Jest `expect` import also admits
`toThrowErrorMatchingSnapshot()` and `toThrowErrorMatchingInlineSnapshot`
with one nonempty literal string or template without interpolation. Both fail
when the callback returns normally, before reading or writing a snapshot.
The check supplies broad throw evidence and gains exact credit only at the
changed boundary. It establishes neither snapshot contents nor an error
payload. An async modifier, negation, visible matcher registration or a
dynamic snapshot receives no such credit.
`crates/ripr/tests/typescript_throw_snapshot_boundary.rs` checks the
rendered finding and the uncredited controls.

### A throw check where the edit starts to throw (#21886)

The same rule reads the reverse replacement, `<` with `<=` or `>` with `>=`.
The boundary input then throws only after the change, so the check fails
before it and passes after it. In both directions:

- `toThrow("text")` is credited when the guard throws a built-in error with a
  literal message that contains the nonempty text;
- the callback may be a block that holds only the call, with or without
  `return`.

On the version where the boundary input passes the guard, the code after it
runs, and it may throw too (`return new Array(n - 101)`). In both directions and
for both spellings of the guard, a check counts only when it would refuse
whatever that code can throw (#23390). Plain code, which no call with literal
arguments can make throw, keeps every check. It is read from the syntax tree:

- `return`, `if`, `for`, `while`, `switch`, `try`, and declarations of one name
  over literals, parameters, names declared there, and operators other than
  `in` and `instanceof`; assignments to such a name. A case of a `switch`
  declares no name outside a block, and a `catch` or `finally` is read like the
  `try` block (#23391);
- array and object literals, with a spread of an array or a string only, and
  functions, which nothing here runs;
- a `const` of the file that holds a literal, and a call of a function of the
  file whose body is plain, at most two calls deep;
- `Math`, `Number`, `String`, `Boolean`, `parseInt`, `console.log` and similar
  globals, `new Date(..)`, and `new Map(..)` or `new Set(..)` over an array
  literal, when neither the function nor its file binds the name;
- `length`, an index and common methods of a number, a string or an array,
  `toLocaleString()` of a number without arguments among them. The compared
  parameter is a number. Another parameter has the kind its annotation names
  only when the test passes a literal of that kind;
- `map`, `filter`, `forEach`, `some`, `every`, `find` and `reduce` with a first
  value, on an array, with a callback written there whose body is plain;
- `JSON.stringify`, without a replacer, of a number, a string, `true`, `false`,
  `null` or an object or array written out from these, without `toJSON`;
- `Object.keys`, `values` and `entries` of an object literal;
- `"text".repeat(n)`, `Array(n)` and `new Array(n)` when `n` is a written whole
  number from 0 to 1,000, or the compared parameter while it still holds such
  a limit of the guard.

What an imported function does with the input is not read, so a bare
`toThrow()` over a call of one stays uncredited.

Another `repeat` or `new Array(..)`, `JSON.parse`, a `toFixed` of a computed
number or of more than 100 digits, BigInt arithmetic, an assignment to a member such as
`length`, a getter and every unlisted shape are not plain. A built-in error can
hold any text, so over such code a check is read as follows:

| Check | Counts when the code after the guard |
|---|---|
| `toThrow()`, a snapshot without an error name | is plain |
| `toThrow(Error)`, `TypeError`, `ReferenceError` | is plain |
| `toThrow(RangeError)` and other built-in classes | only reads values in addition: member reads, unpacking, `in`, `instanceof`, a missing name |
| `toThrow("text")`, `[RangeError: text]` | otherwise only calls or constructs from a relative import, or calls a helper of the file that throws a literal message |
| `[Error: text]` | as above, or names nothing of the file that may throw; no built-in throws a plain `Error` |
| a class of the project | is any code that names no function, class or other value of the file that may throw |

Naming such a value is enough: a helper passed to `map`, a class constructed
without parentheses, an alias, a bound copy. A function of the file may throw
when a function it makes, returns or stores may, whether or not it calls it,
and so may a value that a top-level statement of the file touches. A message that the owner's file
holds twice names no single error when the code after the guard names such a
value. One case stays credited although it may be wrong: a helper from another
file of the project that throws the same message or the same project class.

A limit moved to another value stays uncredited: its new value threw before the
edit as well.

### A positive integer guard and an inline error snapshot (#18988)

For `!Number.isInteger(n) || n <= 0` changed to
`!Number.isInteger(n) || n < 0`, the literal zero passes the integer
check. A Vitest callback at that input can pin the removed
`throw new Error('message')` with the exact inline snapshot
`[Error: message]`. The message must be a nonempty single-line string
literal. The first-statement, binding and argument restrictions above
still apply. Only the comparison operator may change.

Accepting zero can lead to a different exception, for example
`Array(Infinity)` raises a `RangeError`. Both `toThrow()` and
`toThrow(Error)` accept that exception. Neither supplies this evidence.
An external snapshot, another message or class, or a computed expectation
also receives no credit under this rule.

## Metrics

- `tothrow_exact_payload_upgrades_to_exact_error_variant`: fixture
  `typescript_tothrow_exact_oracle` produces `exposed` with
  `observe.summary` containing `exact_error_variant` (validated by
  `cargo xtask fixtures typescript_tothrow_exact_oracle`).
- `tothrow_bare_stays_weakly_exposed`: fixture `typescript_broad_tothrow`
  produces `weakly_exposed` with `oracle_kind: broad_error` (validated by
  `cargo xtask fixtures typescript_broad_tothrow`).
