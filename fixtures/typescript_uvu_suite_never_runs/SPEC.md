# Fixture: typescript_uvu_suite_never_runs

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #11137.

## Given

`dequal(a, b)` in `src/m.ts` compares with `==` instead of `===`. The test file registers
`assert.is(dequal(1, "1"), false)` through `const scalars = suite("scalars")`.
Nothing calls `scalars.run()`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `no_static_path`: uvu runs a suite only when its `run()`
takes the registered tests, so this test does not execute. Counterpart of
`typescript_uvu_suite_runs`.

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (uvu
0.5.6): running the test file with uvu passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:3bf6a039 -> no_static_path
```

## Must Not

- Credit a test in a suite that never runs.
- Infer a runtime mutation result from static evidence.
