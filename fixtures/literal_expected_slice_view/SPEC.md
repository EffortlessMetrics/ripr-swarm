# Fixture: literal_expected_slice_view

Spec: RIPR-SPEC-0228

Owner: analysis-fixtures

Issue: #20422

## Given

`Bag::add` changes `self.items.push(x + 1)` to `self.items.push(x)`. The test calls
`bag.add(20)` and asserts `&bag.items[..] == &[21][..]`. The expected value
does not run `Bag::add`, so the test fails after the edit.

## When

`cargo xtask fixtures literal_expected_slice_view` runs the public diff producer.

## Then

The side-effect finding reads `exposed`. RIPR-SPEC-0108 independently pins the class.

## Must Not

Withhold the credit because the asserted field is read through `[..]`.
