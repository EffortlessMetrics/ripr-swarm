# Fixture: typescript_uvu_suite_runs

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #11137.

## Given

`dequal(a, b)` in `src/m.ts` compares with `==` instead of `===`. The test file registers
`assert.is(dequal(1, "1"), false)` through `const scalars = suite("scalars")` and
ends with `scalars.run()`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: a suite registers and runs a test like uvu's own
`test` (RIPR-SPEC-0243, direct uvu tests).

Separate executed evidence, recorded when the fixture was added (uvu
0.5.6): running the test file with uvu passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:3bf6a039 -> exposed
```

## Must Not

- Report that no test calls `dequal`.
- Infer a runtime mutation result from static evidence.
