# Fixture: pushed_payload_agrees_same_name_local

Spec: RIPR-SPEC-0351

Owner: analysis-fixtures

Issue: #18863

## Given

`add(v: &mut Vec<u32>, x)` changes its push from `x * 2` to `x + 2`. The test calls `add(&mut v, 2)` on a local with the parameter's own name and asserts `assert_eq!(v, vec![4]);`. Both pushes give 4 at `x = 2`, so the test passes on both versions.

## When

`cargo xtask fixtures pushed_payload_agrees_same_name_local` runs the public diff producer.

## Then

The `side_effect` finding does not read `exposed`: the one related call gives the old and the new push the same value. The `call_deletion` finding keeps `exposed`, because without the push the vector is empty.

## Must Not

- Credit the changed pushed value because the test compares the whole vector.
