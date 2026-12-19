# Fixture: rust_field_collection_inline_helper

Spec: RIPR-SPEC-0228

## Given

Both the test and the helper use `Bag::add` to construct a vector.

## When

A test compares the changed field to a field of the helper result, a vector
returned by a helper, or a local initialized from the result's field.

## Then

Deleting the push or changing its payload moves both operands together.
The side-effect finding stays below `exposed` in either operand order.

## Must Not

- Credit the helper result as an independent expected value.
