# Fixture: typescript_unseen_input_with_tested_caller

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21048.

## Given

`f(n)` in `src/m.ts` is the one-line arrow function `n * 2`, changed to
`n * 3`. `g` in `src/g.ts` returns `f(n) + 1`, and `src/g.test.ts` asserts
`g(3)`.

The test of `f` asserts `f(0)`, which is `0` on both versions.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `static_unknown` and names `g`: the test of `f` misses the
edit, and static evidence cannot confirm whether the test of `g` notices it.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change; after it the test of `f` still passes and the test of `g` fails.

```expected-classes
probe:src_m.ts:typescript_preview:bac18cc5 -> static_unknown
```

## Must Not

- Say that no test notices the change, or give a module mock as the reason.
- Infer a runtime mutation result from static evidence.
