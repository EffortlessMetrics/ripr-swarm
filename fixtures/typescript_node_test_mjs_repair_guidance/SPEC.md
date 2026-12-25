# Fixture: typescript_node_test_mjs_repair_guidance

Spec: RIPR-SPEC-0085

Issue: #17346

## Given

The control for `typescript_node_test_tsx_repair_guidance`: the same `node:test`
project and the same undiscriminated `x > 10` -> `x >= 10` edit, with
`.mjs` files that `node --test` loads.

## When

`ripr check` analyzes the diff against the TypeScript preview adapter.

## Then

The repair packet is ready with verify command `node --test test/clamp.test.mjs`.
The suggested assertion is spelled in the related test's own `node:assert` style,
`assert.strictEqual(clamp(10), expected)`, because `node:test` has no `expect`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_clamp.mjs:typescript_preview:f5d44d56 -> weakly_exposed
```

## Must Not

- Suggest a Jest/Vitest `expect(...).toBe(...)` shape for a `node:test` file.
- Withhold the verify command for a loadable `.mjs` file.
