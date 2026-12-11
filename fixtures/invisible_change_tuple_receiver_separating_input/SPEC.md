# Fixture: invisible_change_tuple_receiver_separating_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #19009

## Given

`Unicode::doubled` returned `self.0 * 2` and the diff changes it to `self.0 + 2`. The test asserts `assert_eq!(Unicode(5).doubled(), 10);`, which fails on the change (`5 + 2` is `7`).

## When

`cargo xtask fixtures invisible_change_tuple_receiver_separating_input` runs the public diff producer.

## Then

The return-value finding reads `exposed`: the versions differ at the asserted receiver. Control for `invisible_change_tuple_receiver_agreeing_operators`.

## Must Not

- Withhold credit from a tuple-struct literal receiver at which the two versions return different values.
