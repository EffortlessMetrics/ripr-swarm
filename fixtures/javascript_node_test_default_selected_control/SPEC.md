# Fixture: javascript_node_test_default_selected_control

Spec: RIPR-SPEC-0252

Additional contract: RIPR-SPEC-0108; #17986.

## Given

The project of `javascript_node_test_unselected_spec_file`, with the pinning
test in `test/calc.js` instead of `lib/calc.spec.js`. `package.json` has
`"test": "node --test"`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: `node --test` runs every file under a `test`
directory, so the pinning test is selected and keeps its credit.

Separate executed evidence, recorded when the fixture was added (node
22.23.5): `npm test` runs 2 tests; it exits 0 before the change and fails
after it.

```expected-classes
probe:lib_calc.js:typescript_preview:d05993a4 -> exposed
```

## Must Not

- Withdraw credit from a `node:test` file the test script selects.
- Infer a runtime mutation result from static evidence.
