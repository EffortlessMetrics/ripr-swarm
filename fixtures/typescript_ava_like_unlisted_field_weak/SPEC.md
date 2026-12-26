# Fixture: typescript_ava_like_unlisted_field_weak

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0027
Issue: #17553

## Given

`buildProfile` changes as in the other half. The AVA test asserts
`t.like(buildProfile("bo", 18), { name: "bo" })`, a selector that does not list the changed `adult` field.

Run for real with AVA 6 and tsx, the test suite passes on the old tree and on the new tree,
so the tests do not tell the two apart.

## When

```bash
cargo xtask fixtures typescript_ava_like_unlisted_field_weak
```

## Then

The `field_construction` finding reads `weakly_exposed`: `t.like` ignores properties the selector does not
list.

`typescript_ava_like_listed_field_exposed` is the other half of the pair.

## Must Not

- Credit a `t.like` selector that omits the changed field as observing it.
- Claim from static evidence that the test catches the change.
