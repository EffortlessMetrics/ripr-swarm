# Fixture: typescript_returned_clause_no_check_can_tell

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

A TypeScript `isFull(payload)` that returned
`isPlain(payload) && Object.keys(payload).length > 0`. `isPlain` lives in
another module of the package and only computes a value. Both related checks
expect `true`. The test file is not part of the diff, and the rule assumes the
related tests passed before it.

## When

The `&&` becomes `||` (#18936). Run:

```bash
cargo xtask fixtures typescript_returned_clause_no_check_can_tell
```

## Then

Where the old condition gave `true`, both clauses held, so the new one gives
`true` as well. Neither check can tell the two versions apart, and the finding
reads `weakly_exposed`.

## Must Not

- Read the change as `exposed` while no check expects `false`.
- Claim a runtime result from this static fixture.
