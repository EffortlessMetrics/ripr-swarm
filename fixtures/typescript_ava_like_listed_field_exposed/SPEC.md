# Fixture: typescript_ava_like_listed_field_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0027
Issue: #17553

## Given

`buildProfile(name, age)` returns `{ name, adult }`, and the `adult` field changes from `age > 18` to
`age >= 18`. The AVA test (the file imports `ava`) asserts
`t.like(buildProfile("bo", 18), { name: "bo", adult: true })`.

Run for real with AVA 6 and tsx, the test suite fails on the old tree and passes on the new
tree, so the tests do tell the two apart.

## When

```bash
cargo xtask fixtures typescript_ava_like_listed_field_exposed
```

## Then

The `field_construction` finding reads `exposed` with an exact-value, strong related test: AVA's `t.like`
compares each listed property exactly, and the selector lists the changed field.

`typescript_ava_like_unlisted_field_weak` is the other half of the pair.

## Must Not

- Read AVA's `t.like` as a loose relational check when the selector lists the changed field.
- Claim from static evidence that the test catches the change.
