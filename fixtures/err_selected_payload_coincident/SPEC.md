# Fixture: err_selected_payload_coincident

Spec: RIPR-SPEC-0197

## Given

The edit replaces the payload `count - 58` with `2` in the sole
`Err(OrderError::TooMany(..))` arm of `check`. The assertion calls
`check(60)` and expects `Err(OrderError::TooMany(2))`. It passes on both
owners. At 64 the same arm returns 6 before the change and 2 after.

## When

`cargo xtask fixtures err_selected_payload_coincident` examines both
probes on the changed line.

## Then

The `error_path` and `return_value` findings remain `weakly_exposed`.
The exact tuple-variant pin at 60 does not discriminate the differing
payloads observed at another reachable input. The companion fixture
`err_one_line_tail_if_payload_exact_pin` retains the discriminating
literal-to-literal case.

## Must Not

Use an input outside the error arm as a difference witness, downgrade
an equivalent rewrite, or promote a finding from an inconclusive fold
(#17309).
