# Fixture: literal_row_exit_residuals

Spec: RIPR-SPEC-0197

## Given

`over` changed from `qty > 10` to `qty >= 10`. Each test ends the run before
its pins `assert_eq!(over(10), true)` and `assert_eq!(over(9), false)`: through
a helper that exits inside a tuple, an array, a struct literal, a cast or a
sum, a helper handed to `Some(..).map`, an associated function, a function of
a module, a function-pointer alias, a `while true` or labeled `loop` helper,
and a bound always-`Err` value under `?` (#19595).

## When

The exact diff is analyzed.

## Then

Neither finding reads `exposed`: the pins never run, so no test observes the
boundary.

## Must Not

- Credit a pin that an earlier unconditional exit keeps from running.
