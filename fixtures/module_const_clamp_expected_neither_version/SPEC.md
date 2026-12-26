# Fixture: module_const_clamp_expected_neither_version

Spec: RIPR-SPEC-0197

## Given

Issue #19662, review of PR #19690. The `.min(5_000)` clamp over a
`BASE_MS`-based value of `module_const_clamp_separating_input_exposed`. The
related test asserts `delay_ms(6) == 999`. The owner returns 6400 before the
change and 5000 after it, so the assertion fails on both versions.

## When

The exact diff is analyzed.

## Then

The return-value finding stays `weakly_exposed`. The owner pin's comparison
reads `BASE_MS` as its literal and evaluates the call on both versions; an
expected integer that neither version returns does not tell them apart, so
the pin is refused.

## Must Not

- Promote the change to `exposed` because the two versions differ at the
  asserted call while the expected value matches neither.
- Use mutation-runtime outcome vocabulary.
