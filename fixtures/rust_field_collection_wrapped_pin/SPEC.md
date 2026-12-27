# Fixture: rust_field_collection_wrapped_pin

Spec: RIPR-SPEC-0228

## Given

`Bag::add` pushes its argument into `items`; `Bag` derives `Debug` and
`PartialEq`.

## When

A test pins the pushed value through a wrapper that does not involve a helper:
`format!("{:?}", c.items)` against the literal `"[20]"`, or
`c.items.as_slice()` against the literal `&[20]`.

## Then

The side-effect finding keeps its exposure: the literal is independent of the
changed method, so the assertion tells the old value from the new one.

## Must Not

- Withhold credit from a wrapped read whose other operand is a literal.
