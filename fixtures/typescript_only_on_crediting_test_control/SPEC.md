# Fixture: typescript_only_on_crediting_test_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17986.

## Given

An exported `price(q)` returns `q * 3`; the change makes it return
`q * 4`. The test file holds two Vitest tests: one asserts
`expect(price(2)).toBe(6)` and the other asserts nothing about `price`.
The pinning test is the one registered with `it.only`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the focused test is the one that runs, and it
pins the changed return value (RIPR-SPEC-0243 rule 20, amended for #17986).

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4, node 22): the suite exits 0 before the change and exits 1 after it.

```expected-classes
probe:src_m.ts:typescript_preview:18702c69 -> exposed
```

## Must Not

- Withdraw the credit of the focused test itself.
- Infer a runtime mutation result from static evidence.
