# Fixture: typescript_returned_arrow_guard_unentered

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21649.

## Given

`setOf` returns `{ match: (value) => { if (value.size === 0) { .. } .. } }`
and the changed line is the guarded `return` inside the `match` arrow. The
only related test asserts the result of `setOf().match(new Set([1]))`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: the guard reads the arrow's own
parameter, and the only call of `match` passes a set of size 1, so the
changed line never runs under the tests.

Separate executed evidence (not a ripr claim): the test passes with
`matched: true` and with `matched: false` on the guarded line by
construction, because no call passes an empty set.

## Must Not

- Credit the exact assertion on the fall-through result to the guarded line.
- Infer a runtime mutation result from static evidence.

```expected-classes
probe:src_m.ts:typescript_preview:146a1f3d -> reachable_unrevealed
```
