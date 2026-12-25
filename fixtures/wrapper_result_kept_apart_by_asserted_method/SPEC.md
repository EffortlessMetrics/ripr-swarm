# Fixture: wrapper_result_kept_apart_by_asserted_method

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20202

## Given

`checkout` returns `discount`'s result unchanged and the test asserts
`checkout(100).min(95) == 90`. `discount` changes `price > 100` to
`price >= 100`, moving `discount(100)` from 100 to 90; `.min(95)` reads 95 and
90, so the test fails on the old version.

## When

`cargo xtask fixtures wrapper_result_kept_apart_by_asserted_method` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`. RIPR-SPEC-0108 independently pins
the class and the finding count.

History-sync join (#17712): the joined tree carries the public
oracle-identity rule, which withholds `exposed` here because the asserted
method call on the wrapper's result is unresolved. The expected files and the
honesty case record the joined reading; the intended reading above is
restored by #17712.

## Must Not

Withhold credit from a wrapper's result only because a method is called on
it.
