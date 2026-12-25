# Fixture: bound_receiver_agreeing_value

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20423

## Given

`ByteSize::part` changes `self.0 / 2` to `self.0 / 4`. The test binds
`let size = ByteSize(0);` and asserts `size.part() == 0`. `0 / 2` and `0 / 4` are both `0`, so the test passes on both versions.

## When

`cargo xtask fixtures bound_receiver_agreeing_value` runs the public diff producer.

## Then

Exactly one return-value finding, `weakly_exposed`. RIPR-SPEC-0108 independently pins the
class and the finding count.

## Must Not

Credit an exact assertion on a bound receiver at which both versions return one value, or
drop the finding.
