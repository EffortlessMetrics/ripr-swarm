# Fixture: javascript_node_test_unselected_spec_file

Spec: RIPR-SPEC-0252

Additional contract: RIPR-SPEC-0108; #17986.

## Given

A CommonJS `price(q)` returns `q * 3`; the change makes it return `q * 4`.
`package.json` has `"test": "node --test"`. The only test that pins the
result, `assert.strictEqual(price(2), 6)`, is registered through `node:test`
in `lib/calc.spec.js`. `test/ok.test.js` holds one unrelated test.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `static_unknown` and names `typescript_conditional_registration`:
`node --test` with no positional argument does not run `*.spec.js`, so the
pinning test never runs and its assertion earns no credit (RIPR-SPEC-0252,
files the `node --test` script does not select).

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (node
22.23.5): `npm test` runs 1 test and exits 0 before the change and after it.

```expected-classes
probe:lib_calc.js:typescript_preview:d05993a4 -> static_unknown
```

## Must Not

- Credit a `node:test` file the package's test script does not select.
- Infer a runtime mutation result from static evidence.
