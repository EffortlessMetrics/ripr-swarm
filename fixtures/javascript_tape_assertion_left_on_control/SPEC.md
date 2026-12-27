# Fixture: javascript_tape_assertion_left_on_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21841.

## Given

The edit changes `n > 10` to `n >= 10`. The only test checks
`label(10)` in a tape assertion with the option `{ skip: false }`, which leaves
the check on. It fails on the old line.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`.

## Must Not

- Withhold credit from a tape assertion whose options leave it on.
- Run any TypeScript runtime; static preview evidence only.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_label.js:typescript_preview:8e97e489 -> exposed
```
