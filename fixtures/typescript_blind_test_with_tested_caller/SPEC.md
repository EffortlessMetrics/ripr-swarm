# Fixture: typescript_blind_test_with_tested_caller

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21048.

## Given

`f(n)` in `src/m.ts` returns `n * 3` instead of `n * 2`. Its own test asserts
`f(0)`, which is 0 on both versions. `g` in `src/g.ts` returns `f(n) + 1`,
and `src/g.test.ts` asserts `g(5)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `static_unknown` and names `g`: the test of `f` misses the
edit, and static evidence cannot confirm whether the test of `g` notices it
(RIPR-SPEC-0243, tested callers).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:ce7fb6f2 -> static_unknown
```

## Must Not

- Say that no test notices the change, or ask for a new test of `f`.
- Infer a runtime mutation result from static evidence.
