# Fixture: typescript_returned_literal_row_expects_other

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

The `typescript_returned_literal_every_row_expects` owner and edit, with one
more table row, `{ input: "https:", out: false }`, that expects `false`.

## When

The body becomes `return true;` (#18936). Run:

```bash
cargo xtask fixtures typescript_returned_literal_row_expects_other
```

## Then

The `false` row fails on the edited code, so a related assertion can notice
the change and the finding keeps `exposed`.

## Must Not

- Read the change as `weakly_exposed` while a row expects a value other than
  the returned literal.
- Claim a runtime result from this static fixture.
