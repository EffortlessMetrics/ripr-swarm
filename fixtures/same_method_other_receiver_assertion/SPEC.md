# Fixture: same_method_other_receiver_assertion

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17875

## Given

The test calls `m.discount(5)` on a `Meta` and then asserts
`f.discount(100) == 100` on a `Flag`. `Meta::discount` changes `price > 100`
to `price >= 100`; `Flag::discount` is a separate method the change does not
touch, so the test passes on both versions.

## When

`cargo xtask fixtures same_method_other_receiver_assertion` runs the public diff producer.

## Then

Exactly one predicate finding, and it is not `exposed`: the only assertion
reads another type's method of the same name. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the assertion because it spells the owner's method name, or drop the
finding.
