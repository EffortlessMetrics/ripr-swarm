# Fixture: receiver_factory_root_renamed_import

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17874

## Given

The integration test imports `chan::alt::make_rx as sender`, so its
`sender::<u32>()` builds a `Receiver`, not the `Sender` the workspace function
spelled `sender` returns. `Sender::send` changes `price > 100` to
`price >= 100`; the test calls `Receiver::send` and passes on both versions.

## When

`cargo xtask fixtures receiver_factory_root_renamed_import` runs the public diff producer.

## Then

Exactly one predicate finding, and it is not `exposed`: the renamed root
import leaves the receiver untyped. RIPR-SPEC-0108 independently pins the
class and the finding count.

## Must Not

Type the receiver from the workspace function that shares the renamed
import's spelling, or drop the finding.
