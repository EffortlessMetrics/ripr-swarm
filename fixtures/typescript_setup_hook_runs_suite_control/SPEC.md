# Fixture: typescript_setup_hook_runs_suite_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21749.

## Given

The edit changes `n > 10` to `n >= 10`. The only test checks
`label(10)`, and the `beforeEach` of its suite reads the context without a skip.
The test runs and fails on the old line.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`.

## Must Not

- Withhold credit from a suite whose setup hook reads the context without a skip.
- Run any TypeScript runtime; static preview evidence only.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_label.ts:typescript_preview:e5bbbb14 -> exposed
```
