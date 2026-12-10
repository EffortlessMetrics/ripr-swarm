# Fixture: rust_trait_default_const_tuple_override

Spec: RIPR-SPEC-0001

## Given

The edit changes the default `Shape::area` from `base() * 2` to
`base() * 2 + 1`. `Square` overrides it with 7 and `Circle` keeps the
default. Their values are stored in the constant tuple `P`.

## When

A test calls `P.0.area()` and expects 7. Its assertion passes on both
versions because field zero is a `Square`.

## Then

The changed default's return-value finding has a weak token relation and
is `reachable_unrevealed`. Switching to field one runs the default and
retains direct owner credit.

## Must Not

Credit the changed default because a different field of the tuple keeps it.
