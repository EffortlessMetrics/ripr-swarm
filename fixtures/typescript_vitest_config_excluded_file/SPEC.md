# Fixture: typescript_vitest_config_excluded_file

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17986.

## Given

`price(qty)` in `src/m.ts` returns `qty * 5`; the change makes it return
`qty * 6`. `package.json` has `"test": "vitest run"`. The only test that pins
the result, `expect(price(2)).toBe(10)`, is in `test/m.test.ts`, which imports
`vitest`. `test/ok.test.ts` holds one unrelated test. `vitest.config.ts` is
`export default { test: { exclude: ["test/m.test.ts", "**/node_modules/**"] } }`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `static_unknown` and names `typescript_conditional_registration`:
the Vitest config excludes the pinning file, so its test never runs and its
assertion earns no credit (RIPR-SPEC-0243, files a Vitest config leaves out).

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` runs 1 test and exits 0 before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:9a48fb9a -> static_unknown
```

## Must Not

- Credit a Vitest test file the project's Vitest config excludes.
- Infer a runtime mutation result from static evidence.
