# Fixture: typescript_jest_config_selected_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17986.

## Given

`price(qty)` in `src/m.ts` returns `qty * 5`; the change makes it return
`qty * 6`. `package.json` has `"test": "jest"` and names no other test
runner. The only test that pins the result, `expect(price(2)).toBe(10)`, is in
`test/m.test.ts`, which imports no runner module: it uses the `it` and
`expect` globals. `test/ok.test.ts` holds one unrelated test.
`jest.config.js` is
`module.exports = { preset: "ts-jest", testPathIgnorePatterns: ["/node_modules/", "<rootDir>/test/other.test.ts"] };`,
which names another file.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the ignore pattern does not match the pinning file,
so the file runs and its exact assertion keeps its credit. This is the control
for `typescript_jest_config_excluded_file`.

Separate executed evidence, recorded when the fixture was added (jest 30.5.2,
ts-jest 29.4.16): `npx jest` runs 2 tests and exits 0 before the
change; after it the pinning test fails and the run exits 1.

```expected-classes
probe:src_m.ts:typescript_preview:9a48fb9a -> exposed
```

## Must Not

- Withdraw a test file the Jest config runs.
- Infer a runtime mutation result from static evidence.
