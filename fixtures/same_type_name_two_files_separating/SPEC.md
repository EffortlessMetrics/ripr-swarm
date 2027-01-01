# Fixture: same_type_name_two_files_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22947

## Given

`door.rs` and `lamp.rs` each declare an enum `State` with a method `step`. In `door.rs` the arm for `Busy(n)` changed from `n - 1` to `n + 1`. The test in `door.rs` enters that arm and compares its result. The test in `lamp.rs` enters the same arm of its own `State`.

## When

`cargo xtask fixtures same_type_name_two_files_separating` runs the public diff producer.

## Then

The finding for the match arm reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away because a second file has a type and a method of the same name.
