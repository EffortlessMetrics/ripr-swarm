# Fixture: javascript_fresh_object_write_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21857.

## Given

The edit changes `n > 10` to `n >= 10`. The only test checks
`label(10)`, the input that separates the two versions. The test file also
calls `Object.defineProperty({}, key, ..)`, which writes to a new object and
leaves the module alone. The test fails on the old line.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`.

## Must Not

- Withhold credit because a test file writes to an object of its own.
- Run any TypeScript runtime; static preview evidence only.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_label.js:typescript_preview:8e97e489 -> exposed
```
