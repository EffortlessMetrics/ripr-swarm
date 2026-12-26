# Fixture: rust_field_collection_method_arg_helper

Spec: RIPR-SPEC-0228

## Given

Both the test and the helper use `Bag::add` to construct a vector.

## When

A test feeds the twin's collection through a method argument that calls the
helper inline (`d.items.extend(make_bag(20).items)`,
`d.items.push(items_of(20)[0])`) and compares it to the changed field.

## Then

Deleting the push or changing its payload moves both operands together.
The side-effect finding stays below `exposed`.

## Must Not

- Credit a helper call in a twin method argument as an independent value.
