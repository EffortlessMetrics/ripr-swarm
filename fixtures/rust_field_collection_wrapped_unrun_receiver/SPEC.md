# Fixture: rust_field_collection_wrapped_unrun_receiver

Spec: RIPR-SPEC-0228

## Given

The test runs `Bag::add` on `c`, then builds `other` from a struct literal
without running the owner on it.

## When

A test compares the formatted field collection of `other` against a literal
(`format!("{:?}", other.items)` against `format!("{:?}", vec![20])`), in the
test itself or inside a same-file helper the test calls with `&other`
(#20020).

## Then

The assertion passes on both the old (`x + 1`) and new (`x`) code, so it
cannot tell the versions apart. Both findings stay below `exposed`.

## Must Not

- Credit a wrapped field comparison on a receiver the owner never ran on,
  in the test or through a same-file helper fed with that receiver.
