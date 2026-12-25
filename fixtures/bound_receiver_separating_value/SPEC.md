# Fixture: bound_receiver_separating_value

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20423

## Given

`ByteSize::part` changes `self.0 / 2` to `self.0 / 4`. The test binds
`let size = ByteSize(4);` and asserts `size.part() == 1`. The old version returns `2` there and the changed one `1`, so the test fails on the old
version.

## When

`cargo xtask fixtures bound_receiver_separating_value` runs the public diff producer.

## Then

Exactly one return-value finding, `exposed`. RIPR-SPEC-0108 independently pins the class
and the finding count.

## Must Not

Withhold the credit because the receiver is a local rather than spelled in the assertion.
