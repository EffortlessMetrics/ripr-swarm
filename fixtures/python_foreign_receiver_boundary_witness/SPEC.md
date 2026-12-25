# Fixture: python_foreign_receiver_boundary_witness

Spec: RIPR-SPEC-0028

## Given

`Eligible.check` changes `return x > 3` to `return x >= 3`. Two tests call it
with `5` and `4`, which both versions accept. The same tests also assert
`Other().check(3) == True` and `other.check(3) == True` on `other = Other()`.
`Other.check` is a different method that always returns `True`, so `3` never
reaches the changed comparison.

## When

`cargo xtask fixtures python_foreign_receiver_boundary_witness`

## Then

The finding is `weakly_exposed`, not `exposed`. No call of the owner passes
`3`, so the suite passes with either comparison. A method call on a receiver
bound to another class is not an owner call, so its argument cannot serve as
the boundary input (#11044).

## Must Not

Promote the finding to `exposed` through `Other().check(3)` or
`other.check(3)`. The governed RIPR-SPEC-0108 honesty corpus independently
forbids promotion.
