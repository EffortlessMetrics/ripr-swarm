# Fixture: module_const_clamp_rebound_integer_type

Spec: RIPR-SPEC-0197

## Given

Issue #19662, review of PR #19690. The owner's file rebinds an integer type
name, `type u64 = u8;`, and `BASE_MS: u64 = 200`. The diff changes
`BASE_MS.saturating_add(n).max(10)` to `BASE_MS.saturating_add(n + 1).max(10)`.
The related test asserts `delay_ms(60) == 255`: both versions saturate at the
`u8` bound, so the test passes on each.

## When

The exact diff is analyzed.

## Then

The return-value finding stays `weakly_exposed`. The const reading evaluates
each integer type in its built-in range (it would read 260 and 261 here), so
a file that rebinds an integer type name keeps the owner unpinned behind a
collapsing step, as before the const was read.

## Must Not

- Promote the change to `exposed` from values computed in the built-in `u64`
  range when the file rebinds `u64`.
- Use mutation-runtime outcome vocabulary.
