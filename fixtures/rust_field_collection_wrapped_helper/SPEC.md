# Fixture: rust_field_collection_wrapped_helper

Spec: RIPR-SPEC-0228

## Given

Both the test and the helper use `Bag::add` to construct a vector.

## When

A test compares the changed field to a helper result that sits inside a
struct-literal field initialiser (`Bag { items: make_bag(20).items }.items`,
`Wrapper { v: .. }.v`) or a turbofish `Ok` wrapper
(`Ok::<_, ()>(make_bag(20)).unwrap().items`).

## Then

Deleting the push or changing its payload moves both operands together.
The side-effect finding stays below `exposed`: neither the whole-object
observer nor the field-collection read credits the wrapped helper.

## Must Not

- Credit a wrapped helper result as an independent expected value.
- Split an assertion operand at a comma inside a turbofish generic list.
