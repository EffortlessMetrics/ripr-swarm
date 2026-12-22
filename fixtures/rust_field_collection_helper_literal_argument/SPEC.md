# Fixture: rust_field_collection_helper_literal_argument

Spec: RIPR-SPEC-0228

## Given

`Bag::add` pushes a value onto `items`.

## When

A test adds to a bag and calls a same-file helper
`check(b: &Bag, want: &[u32])`, which compares `format!("{:?}", b.items)`
with `format!("{:?}", want)`. The only call passes a literal slice
(`check(&c, &[20])`) at `want`'s position (#20007).

## Then

The expected side holds only literals, as the in-test form
`format!("{:?}", vec![20])` does, so the #19658 helper refusal does not apply
and the field comparison keeps its plain verdict. On this composed tree that
verdict is `weakly_exposed` with `identity_unresolved`: the public identity
gate does not follow an assertion inside a same-file helper to the changed
push. That is an under-credit tracked in #17712; without the gate the push
reads `exposed`, and it must return there when #17712 closes.
A helper argument that is not literal-only (`&make_bag(20).items`) stays
withheld in `rust_field_collection_wrapped_helper`.

## Must Not

- Read a helper argument that is not literal-only (`&make_bag(20).items`, a
  local) as literals.
- Credit a helper whose parameter is rebound inside the helper, or a helper
  name with more than one body.
- Use mutation-runtime outcome vocabulary.
