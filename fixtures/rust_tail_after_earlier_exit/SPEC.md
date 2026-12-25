# Fixture: rust_tail_after_earlier_exit

Spec: RIPR-SPEC-0164

Issue: #20277

## Given

`parse(s: &str)` returns early from
`if s.starts_with('-') { return Err(E::Invalid(0)); }`, and the edit adds two
tail lines, `.ok()` and `.ok_or(E::Other)`. The test asserts
`parse("-1") == Err(E::Invalid(0))`: its literal argument takes the early
return, so the call never runs the tail. (#20277 also adds the guard in the
same edit; `crates/ripr/tests/rust_tail_after_earlier_exit.rs` covers that
form.)

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_tail_after_earlier_exit`.

## Then

The call's literal argument decides the `starts_with` guard, so the exact
pin returns the guard's value and confirms nothing about the added tail
lines. Both tail `return_value` findings read `weakly_exposed` with the
earlier-exit summary.

## Must Not

- Read `exposed` for a changed return line from a pin whose own call
  returns before that line runs.
