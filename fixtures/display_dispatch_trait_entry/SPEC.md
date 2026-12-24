# Fixture: display_dispatch_trait_entry

Spec: RIPR-SPEC-0108

## Given

heck's shape with two formatting types: `transform` is called from both
`impl fmt::Display for AsKebab { fn fmt }` and `impl fmt::Display for AsShout
{ fn fmt }`. Each is formatted by a trait impl method of `Word`
(`impl ToKebab for Word { fn to_kebab(&self) { AsKebab(&self.0).to_string() } }`
and the same for `ToShout`). `Plain` also implements `ToKebab`, without
formatting anything. The integration tests pin `Word::new("AB").to_kebab()`
and `Plain::new("A B").to_kebab()`.

## When

```bash
cargo xtask fixtures display_dispatch_trait_entry
```

## Then

`transform` has two callers, each reached through a reach-only formatting
hop, so the chain through the first (`fmt` for `AsKebab`, then `to_kebab`)
stands. `to_kebab` is a trait impl method, and `lowers_words` calls it on a
`Word` built by `Word::new`, so the test is related as `helper_owner_call`.
The formatting hop forwards no value, so the finding is
`propagation_unknown`, neither `no_static_path` nor `exposed`.

## Must Not

- Relate `plain_keeps_case`: its receiver is a `Plain`, whose `to_kebab`
  formats nothing.
- Read `transform` as `exposed` or `weakly_exposed` through the exact pin on
  `to_kebab`.
