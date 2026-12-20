# Fixture: direct_collection_unlent_same_name_local

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #18861

## Given

`add(v: &mut Vec<u32>, x)` changes its push from `x * 2` to `x * 3`. The test lends another local (`add(&mut w, 2)`) and then asserts a fresh literal local that only shares the parameter's name: `let v = vec![4]; assert_eq!(v, vec![4]);`. It passes for any push, and with the push deleted.

## When

`cargo xtask fixtures direct_collection_unlent_same_name_local` runs the public diff producer.

## Then

Neither the `side_effect` nor the `call_deletion` finding reads `exposed`. The asserted `v` is never borrowed mutably by the test, so it cannot be the collection the owner wrote.

## Must Not

- Credit the owner's push because a test local has the name of the owner's parameter.
