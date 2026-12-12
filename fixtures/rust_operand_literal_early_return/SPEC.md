# Fixture: rust_operand_literal_early_return

Spec: RIPR-SPEC-0094

## Given

The tail of `similarity` changes from `100 - dist(a, b) * 100 / len` to
`100 - dist(a, b) * 90 / len`. The only test pins
`assert_eq!(100, similarity("", ""))`, which takes the early `return 100`.

## When

`ripr check` analyzes the changed tail.

## Then

The tail is not `exposed`. The assertion's expected value `100` is one operand
of the changed expression, not its result, so it confirms no observation
(#18046).

## Must Not

Promote the tail from the shared literal. Empty inputs never run the tail, so
any tail mutation (`* 90` to `* 80`, `-` to `+`) leaves the test passing.
