# Fixture: invisible_change_constructed_receiver_agreeing_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #18865

## Given

`ByteSize::part` returned `self.0 / 2` and the diff changes it to `self.0 / 4`. The only related test asserts `assert_eq!(ByteSize::b(0).part(), 0);`, and `ByteSize::b` stores `n + 1`, so the receiver holds `1`: `1 / 2` and `1 / 4` are both `0` and the test passes on both versions.

## When

`cargo xtask fixtures invisible_change_constructed_receiver_agreeing_input` runs the public diff producer.

## Then

The return-value finding reads `weakly_exposed`: the receiver is read through the type's own constructor fn, and both versions return `0` at the value it stores (#18865).

## Must Not

- Promote the divisor edit to `exposed` from an exact assertion on a constructed receiver at which both versions give the same result.
