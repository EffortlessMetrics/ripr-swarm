# Fixture: literal_row_early_exit

Spec: RIPR-SPEC-0197

## Given

`over` changed from `qty > 10` to `qty >= 10`. The test calls a same-file
`fn finish(_: u32) -> bool { std::process::exit(0) }` before the pins
`assert_eq!(over(10), true)` and `assert_eq!(over(9), false)` (#19523).

## When

The exact diff is analyzed.

## Then

Neither finding reads `exposed`: the helper ends the test binary with a
success status, so no pin runs.

## Must Not

- Credit a pin that a root statement naming a process-exiting same-file
  function keeps from running.
