# RIPR-SPEC-0243 addendum: both versions of a function an object or a factory holds

It belongs to the two-version check of [RIPR-SPEC-0243](../RIPR-SPEC-0243-typescript-oracle-and-reach-rules.md).

**An exact assertion that gives one value on both versions earns no credit when
the changed function is held by its owner (#22824).** The owner is the top-level
name of the module; the held function is the innermost function of it with the
changed text inside:

```ts
export const o = { f(x: number) { return x * 4; } };     // was x * 3
export function make() { return { f(x: number) { return x * 4; } }; }
export function curry(k: number) { return (x: number) => x * 4; }

expect(o.f(0)).toBe(0);          // each passes on both versions
expect(make().f(0)).toBe(0);
expect(curry(1)(0)).toBe(0);
```

The check runs every related assertion on both versions, as for a declared
function, and then looks for an input of the held function near a tested one, or
an argument of its factory, on which the versions differ. The finding names the
function the way a caller reaches it (`o.f`, `make(..).f`, `curry(..)`).

There is no answer, and the finding keeps its class, when

- other code of the owner writes a name the function closes over, or the owner
  uses `this`: a call in between can then change the state;
- the function is handed to a call as an argument, or stands more than one
  function deep in its owner;
- the test file writes the object, spies on it, or passes it on.

An `async` function or a generator beside the changed one does not stop the
check; a changed one does. Two functions are never taken for two different
results.

## Tests

- `crates/ripr/tests/typescript_held_function.rs::a_same_result_earns_no_credit_through_an_object_or_a_factory`
- `crates/ripr/tests/typescript_held_function.rs::a_test_that_notices_the_change_keeps_its_credit`
