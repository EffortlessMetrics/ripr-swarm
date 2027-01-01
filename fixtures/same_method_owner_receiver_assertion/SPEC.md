# Fixture: same_method_owner_receiver_assertion

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17875

## Given

The test asserts `m.discount(100) == 90` on a `Meta`. `Meta::discount`
changes `price > 100` to `price >= 100`; the test fails on the old version.
`Flag` declares a same-named method the test never calls.

## When

`cargo xtask fixtures same_method_owner_receiver_assertion` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`: the assertion reads the owner on
its own receiver. RIPR-SPEC-0108 independently pins the class and the finding
count.

## Must Not

Withhold credit because another workspace type declares a method of the same
name.
