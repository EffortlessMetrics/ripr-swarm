# Fixture: rust_field_name_for_another_reason

Spec: RIPR-SPEC-0094

Issue: #23146

## Given

`Item::total(&self)` returned `self.size * self.cap` and now returns
`self.size + self.cap`. The unit test counts the digits of the total and calls
that count `size`: `let size = item.total().to_string().len()`, then
`assert_eq!(size, 2)`. Both 45 and 14 have two digits.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_field_name_for_another_reason`.

## Then

The changed line only reads the field `size`. The test's `size` is a local that
holds a digit count, so it confirms nothing about the changed line. The finding
reads `weakly_exposed`, as it does when the local is named `digits`.

## Must Not

- Read `exposed` because the assertion spells the name of a field that the
  changed line reads.
