# Fixture: same_type_name_root_export_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #23219

## Given

`door.rs` and `lamp.rs` each declare an enum `State` with a method `step`. In `door.rs` the arm for `Busy(n)` changed from `n - 1` to `n + 1`. The test in `door.rs` never enters that arm. `lib.rs` holds `pub use lamp::State;`, and the tests in `tests/steps.rs` import `State` from the crate root and call `step` as a method and by path.

## When

`cargo xtask fixtures same_type_name_root_export_agreeing` runs the public diff producer.

## Then

The finding for the match arm reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the tests in `steps.rs`: they run the method of the other `State` and pass on both versions.
