# Fixture: typescript_seen_input_with_tested_caller_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21048.

## Given

`f(n)` in `src/m.ts` is the one-line arrow function `n * 2`, changed to
`n * 3`. `g` in `src/g.ts` returns `f(n) + 1`, and `src/g.test.ts` asserts
`g(3)`.

The test of `f` asserts `f(4)`, which is `8` only before the change.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the test of `f` fails after the change, whatever
the test of `g` does. Positive control for
`typescript_unseen_input_with_tested_caller`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change; after it both tests fail.

```expected-classes
probe:src_m.ts:typescript_preview:bac18cc5 -> exposed
```

## Must Not

- Withdraw the credit of a direct test that notices the change.
- Infer a runtime mutation result from static evidence.
