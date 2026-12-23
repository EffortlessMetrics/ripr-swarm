# Fixture: rust_twin_collection_read_helper_built

Spec: RIPR-SPEC-0228

## Given

`c.add(20)` runs the owner. The other compared side is built through a helper function (`make_bag(20)`) in one test and through a builder (`Bag::new().with(20)`) in another, both of which run the owner out of sight, and through a reassignment, a pattern `let` and a `&mut` borrow into a helper that calls the owner; then `assert_eq!(c.items, d.items)` compares the collections (#18003). Four more tests compare `c.items` against a block, `if` or `match` expression that calls the helper (#18413). A wrong push moves both sides together.

## When

`ripr check` analyzes the changed push argument (`x + 1` -> `x`).

## Then

The finding is not `exposed`: ripr cannot show the other side independent of the owner, so it withholds the credit.

## Must Not

Credit the comparison as an observer of the pushed value.
