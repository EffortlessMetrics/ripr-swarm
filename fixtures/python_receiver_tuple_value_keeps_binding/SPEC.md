# Fixture: python_receiver_tuple_value_keeps_binding

Spec: RIPR-SPEC-0238

Governing issue: #17878.

## Given

The test binds `v = Version(5)` once. `v` then appears in a tuple value
(`pair = v, old`) and on the value side of a tuple assignment to other names
(`first, second = old, v`); neither binds `v`. The asserted `v.bump_pre("")`
call runs the changed `Version.bump_pre` and the assertion reads the changed
`pre` field.

## When

`cargo xtask fixtures python_receiver_tuple_value_keeps_binding`

## Then

Exactly one finding, `exposed`. Native Python passes on the old
`Version.bump_pre` and fails on the new one.

## Must Not

Lose the credit: only a second binding of the receiver withholds it. This is
the control of `python_receiver_rebound_by_tuple_target`.
