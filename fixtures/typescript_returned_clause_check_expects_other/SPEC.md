# Fixture: typescript_returned_clause_check_expects_other

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

The `typescript_returned_clause_no_check_can_tell` owner and edit, with one
more check, `expect(isFull({})).toBe(false)`.

## When

The `&&` becomes `||` (#18936). Run:

```bash
cargo xtask fixtures typescript_returned_clause_check_expects_other
```

## Then

The edited condition gives `true` for `{}`, so the added check can notice the
change and the finding keeps `exposed`.

## Must Not

- Read the change as `weakly_exposed` while a check expects the other result.
- Claim a runtime result from this static fixture.
