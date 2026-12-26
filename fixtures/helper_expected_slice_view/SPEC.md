# Fixture: helper_expected_slice_view

Spec: RIPR-SPEC-0228

Owner: analysis-fixtures

Issue: #20422

## Given

`Bag::add` changes `self.items.push(x + 1)` to `self.items.push(x)`. The test calls
`bag.add(20)` and asserts `&bag.items[..] == &make_bag(20).items[..]`. `make_bag` runs
`Bag::add` too, so both sides move together and the test passes on both versions.

## When

`cargo xtask fixtures helper_expected_slice_view` runs the public diff producer.

## Then

The side-effect finding reads `weakly_exposed`. RIPR-SPEC-0108 independently pins the class.

## Must Not

Credit the comparison because both sides are read through `[..]`.
