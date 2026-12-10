# Fixture: pushed_payload_agrees_field_projection

Spec: RIPR-SPEC-0351

Owner: analysis-fixtures

Issue: #18863

## Given

`add(v: &mut Vec<u32>, x)` changes its push from `x * 2` to `x + 2`. The test calls `add(&mut b.0, 2)` on a field of a local and asserts `assert_eq!(b.0, vec![4]);`. Both pushes give 4 at `x = 2`, so the test passes on both versions.

## When

`cargo xtask fixtures pushed_payload_agrees_field_projection` runs the public diff producer.

## Then

The `side_effect` finding does not read `exposed`: the one related call gives the old and the new push the same value. The `call_deletion` finding keeps `exposed`, because without the push the vector is empty.

## Must Not

- Credit the changed pushed value because the test compares the whole vector.
