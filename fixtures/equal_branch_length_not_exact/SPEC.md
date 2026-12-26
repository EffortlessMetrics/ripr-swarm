# Fixture: equal_branch_length_not_exact

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20307

## Given

`tiers` returns one of two vectors and the test asserts
`tiers(10).len() == 2`. `tiers` changes `quantity >= 10` to `quantity > 10`, so
`tiers(10)` returns the other branch. Both branches return two elements, so the
test passes on both versions.

## When

`cargo xtask fixtures equal_branch_length_not_exact` runs the public diff producer.

## Then

Exactly one predicate finding, `weakly_exposed`. RIPR-SPEC-0108 independently pins the
class and the finding count.

## Must Not

Credit an exact assertion on a method result both branches give, or drop the
finding.
