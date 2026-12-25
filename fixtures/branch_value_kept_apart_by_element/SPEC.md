# Fixture: branch_value_kept_apart_by_element

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20307

## Given

`tiers` returns one of two vectors and the test asserts
`tiers(10)[0] == "bulk"`. `tiers` changes `quantity >= 10` to `quantity > 10`,
so `tiers(10)` returns the other branch, whose first element is `"std"`. The
test passes before the edit and fails after it.

## When

`cargo xtask fixtures branch_value_kept_apart_by_element` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`. RIPR-SPEC-0108 independently pins the
class and the finding count.

## Must Not

Withhold credit from an operand that differs between the two branches.
