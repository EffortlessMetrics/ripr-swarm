# Fixture: same_method_other_receiver_inline_constructor

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17875

## Given

The test builds a `Meta` as `mk::Meta::new(1)`, drops `m.discount(100)`, and
asserts `mk::Flag::new(1).discount(100) == 100`: the receiver is an inline,
crate-qualified constructor of another type. `Meta::discount` changes
`price > 100` to `price >= 100`; `Flag::discount` is not touched, so the test
passes on both versions.

## When

`cargo xtask fixtures same_method_other_receiver_inline_constructor` runs the public diff producer.

## Then

Exactly one predicate finding, and it is not `exposed`: the receiver relation
binds the asserted call to `Flag`, not to the changed owner. RIPR-SPEC-0108
independently pins the class and the finding count.

## Must Not

Credit the assertion because it spells the owner's method name on a
constructor call, or drop the finding.
