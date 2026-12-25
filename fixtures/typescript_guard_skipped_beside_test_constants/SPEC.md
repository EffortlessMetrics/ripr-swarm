# Fixture: typescript_guard_skipped_beside_test_constants

Spec: RIPR-SPEC-0243

## Given

The only test calls `price(3, 'FULL')` and expects the fallthrough value
`EXPECTED`. The test file also declares two file-level constants,
`const fixtures: any = {};` (named nowhere else) and `const EXPECTED = 30;`.
The diff changes the value returned inside `if (coupon === 'HALF')`.

## When

Analyze the edit in `diff.patch` with the TypeScript adapter.

## Then

The finding on line 4 is `reachable_unrevealed`. A literal constant cannot
run code or change the argument the test passes, so `'FULL'` still provably
skips the `'HALF'` arm and the assertion cannot notice the change.

```expected-classes
probe:src_price.ts:typescript_preview:70bcb6a2 -> reachable_unrevealed
```

## Must Not

- Credit an assertion on the fallthrough value to the changed arm.
- Read a test-file constant passed as the argument as its literal value, or
  tolerate a mutable constant the file names again, a non-literal
  initializer, or a constant that shadows `undefined`, `NaN` or `Infinity`.
