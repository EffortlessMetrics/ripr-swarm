# Fixture: same_method_number_receiver_boundary_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21039

## Given

`Buffer::wrapping_add` changes `x > 5` to `x >= 5`. The test asserts
`real.wrapping_add(9) == 10` on a `Buffer`, far from the boundary, and
`5u32.wrapping_add(5) == 10`, which runs `u32::wrapping_add` at the boundary
value. Both assertions pass on both versions.

## When

`cargo xtask fixtures same_method_number_receiver_boundary_input` runs the public diff producer.

## Then

Exactly one predicate finding, and it is `weakly_exposed`: the number
method's argument is not a boundary input of the owner, so it cannot pair
with the far exact assertion. RIPR-SPEC-0108 independently pins the class and
the finding count.

## Must Not

Pair the `u32` call's argument with the owner's exact assertion, or drop the
finding.
