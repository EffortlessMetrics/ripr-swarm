# Fixture: javascript_one_line_export_throw_message

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

A one-line exported `parse()` throws `new Error('new')`. Its only `node:test`
test runs `assert.throws(() => parse(), { message: 'new' })`.

## When

The throw message changes from `'old'` to `'new'`. Run:

```bash
cargo xtask fixtures javascript_one_line_export_throw_message
```

## Then

No other throw site in the owner can carry the pinned message, so the change
reads `exposed` with an exact error oracle (#19522 follow-up to #18868).

## Must Not

- Demote the `{ message: 'new' }` payload to `weakly_exposed` because the
  owner source omits the `export` prefix from the changed file line.
- Claim a runtime result from this static fixture.