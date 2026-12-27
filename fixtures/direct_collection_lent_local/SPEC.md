# Fixture: direct_collection_lent_local

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #18861

## Given

`add(v: &mut Vec<u32>, x)` changes its push from `x * 2` to `x * 3`. The test lends `v` itself (`add(&mut v, 2)`) and asserts `assert_eq!(v, vec![4]);`, which fails on the change.

## When

`cargo xtask fixtures direct_collection_lent_local` runs the public diff producer.

## Then

Both findings read `exposed`: the asserted local is the one the test lent to the owner. Control for `direct_collection_unlent_same_name_local`.

## Must Not

- Withhold credit from a collection the test passes to the owner with `&mut`.
