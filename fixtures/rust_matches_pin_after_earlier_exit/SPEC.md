# Fixture: rust_matches_pin_after_earlier_exit

Spec: RIPR-SPEC-0164

Issue: #23526

## Given

`check(n)` returns `Err(E::Negative)` from `if n < 0`, and the edit changes
the error of the later `if n > 100` guard from `E::TooBig` to `E::Negative`.
The test checks the call that enters the changed guard only loosely,
`assert!(check(200).is_err())`, and pins the variant on another call,
`let got = check(-1); assert!(matches!(got, Err(E::Negative)))`, whose
literal argument takes the earlier return. (The same pin written in place,
`matches!(check(-1), ..)`, is withheld on `main` by the shared-error rule of
#22314; the bound form was not, and `crates/ripr/tests/rust_tail_after_earlier_exit.rs`
covers both.)

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_matches_pin_after_earlier_exit`.

## Then

The `matches!` pin reads a call that returns before the changed line, so
it confirms nothing about that line. The only assertion on the call that
does run it is the broad `is_err()`. The `error_path` and `return_value`
findings read `weakly_exposed` with the earlier-exit summary.

## Must Not

- Read `exposed` for a changed error variant from a `matches!` pin whose
  own call returns before the changed line runs, because another call
  enters the changed guard.
