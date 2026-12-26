# Fixture: literal_row_dead_pin

Spec: RIPR-SPEC-0197

## Given

`over` changed from `qty > 10` to `qty >= 10`. Each test pins `over(9)` and
reaches the boundary pin `assert_eq!(over(10), true)` only after a `panic!` or
after a process exit (#19595).

## When

The exact diff is analyzed.

## Then

The return-value finding does not read `exposed`: the boundary literal sits in
an assertion no test run reaches, so it is not an input the tests feed.

## Must Not

- Credit the boundary literal of a pin that never runs through the
  return-value family.
