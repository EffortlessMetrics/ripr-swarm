# Fixture: typescript_jest_config_excluded_file

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17986.

## Given

`price(qty)` in `src/m.ts` returns `qty * 5`; the change makes it return
`qty * 6`. `package.json` has `"test": "jest"` and names no other test
runner. The only test that pins the result, `expect(price(2)).toBe(10)`, is in
`test/m.test.ts`, which imports no runner module: it uses the `it` and
`expect` globals. `test/ok.test.ts` holds one unrelated test.
`jest.config.js` is
`module.exports = { preset: "ts-jest", testPathIgnorePatterns: ["/node_modules/", "<rootDir>/test/m.test.ts"] };`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `static_unknown` and names `typescript_conditional_registration`:
Jest provides the globals, no other runner is named, and the Jest config
ignores the pinning file, so its test never runs and its assertion earns no
credit (RIPR-SPEC-0243, files a Jest config leaves out).

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (jest 30.5.2,
ts-jest 29.4.16): `npx jest` runs 1 test and exits 0 before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:9a48fb9a -> static_unknown
```

## Must Not

- Credit a test file the project's Jest config ignores.
- Infer a runtime mutation result from static evidence.
