# Fixture: receiver_factory_root_plain_import

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17874

## Given

The integration test imports `chan::sender` under its own name and pins
`s.send(100)` to `Err(101)`. `Sender::send` changes `price > 100` to
`price >= 100`; the test fails on the old version.

## When

`cargo xtask fixtures receiver_factory_root_plain_import` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`: a plain root import keeps the
factory's declared return type as the receiver's type. RIPR-SPEC-0108
independently pins the class and the finding count.

## Must Not

Withhold the receiver relation because the root has a `use` of the factory's
own name.
