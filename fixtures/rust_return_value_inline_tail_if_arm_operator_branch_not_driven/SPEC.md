# Fixture: rust_return_value_inline_tail_if_arm_operator_branch_not_driven

Spec: RIPR-SPEC-0001

Owner: analysis-fixtures

Issue: #15274

## Given

The then-arm of a one-line tail `if` inside an `Add` impl changes from
`Money(self.0 + other.0)` to `Money(other.0 + self.0)`. The only test
reaches the owner through the `+` operator with `Money(2) + Money(3)`,
which takes the unchanged else-arm, and pins `Money(0)`. It passes on the
old code and on the new. This is the false promotion an earlier #16150
candidate reported as `exposed` in hosted proof.

## When

`cargo xtask fixtures rust_return_value_inline_tail_if_arm_operator_branch_not_driven` runs the public diff analyzer.

## Then

The `return_value` finding on the changed arm is not `exposed`: the
pinned operator call never takes the changed arm.

## Must Not

- Promote the finding to `exposed` because the assertion pins the
  operator's result.
