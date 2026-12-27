# Fixture: typescript_vitest_globals_selected_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17986.

## Given

`price(qty)` in `src/m.ts` returns `qty * 5`; the change makes it return
`qty * 6`. `package.json` has `"test": "vitest run"` and names no other test
runner. The only test that pins the result, `expect(price(2)).toBe(10)`, is in
`test/m.test.ts`, which imports no runner module: it uses the `it` and
`expect` globals. `test/ok.test.ts` holds one unrelated test.
`vitest.config.ts` is
`export default { test: { globals: true, exclude: ["test/other.test.ts", "**/node_modules/**"] } }`,
which names another file.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the config's `exclude` does not match the pinning
file, so the file runs and its exact assertion keeps its credit. This is the
control for `typescript_vitest_globals_excluded_file`.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` runs 2 tests and exits 0 before the change; after it the pinning test fails and the run exits 1.

```expected-classes
probe:src_m.ts:typescript_preview:9a48fb9a -> exposed
```

## Must Not

- Withdraw a globals test file the Vitest config runs.
- Infer a runtime mutation result from static evidence.
