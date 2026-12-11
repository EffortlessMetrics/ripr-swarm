# Fixture: invisible_change_tuple_receiver_agreeing_operators

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #19009

## Given

`Unicode::doubled` returned `self.0 * 2` and the diff changes it to `self.0 + 2`. The only related test asserts `assert_eq!(Unicode(2).doubled(), 4);`, and `2 * 2` equals `2 + 2`, so the test passes on both versions.

## When

`cargo xtask fixtures invisible_change_tuple_receiver_agreeing_operators` runs the public diff producer.

## Then

The return-value finding reads `weakly_exposed`: the method is folded through the tuple field the receiver literal spells, and both versions return `4` there (#19009).

## Must Not

- Promote the operator swap to `exposed` from an exact assertion on a receiver at which both operators give the same result.
