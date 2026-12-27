# Fixture: pushed_payload_separates_field_projection

Spec: RIPR-SPEC-0351

Owner: analysis-fixtures

Issue: #18863

## Given

`add(v: &mut Vec<u32>, x)` changes its push from `x * 2` to `x + 2`. The test calls `add(&mut b.0, 3)` and asserts `assert_eq!(b.0, vec![6]);`, which fails on the change (the new push gives 5).

## When

`cargo xtask fixtures pushed_payload_separates_field_projection` runs the public diff producer.

## Then

Both findings read `exposed`: the related call separates the two pushes. Control for `pushed_payload_agrees_field_projection`.

## Must Not

- Withhold credit when the tested call gives the old and the new push different values.
