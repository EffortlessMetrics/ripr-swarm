# Fixture: module_const_clamp_other_caller_equal_input

Spec: RIPR-SPEC-0197

## Given

Issue #19662, review of PR #19690. The `.min(5_000)` clamp over a
`BASE_MS`-based value of `module_const_clamp_separating_input_exposed`, but the
related test asserts only `delay_ms(0)`, where both versions return 100, and
the owner has a second production caller. The other caller stops the
every-assertion reading, so only the owner pin's own per-call reading is left
to notice that the asserted call cannot tell the versions apart.

## When

The exact diff is analyzed.

## Then

The return-value finding stays `weakly_exposed`. The owner pin's comparison
reads `BASE_MS` as its literal, evaluates `delay_ms(0)` on both versions to the
same value and refuses the pin. The test passes on the code before and after
the change.

## Must Not

- Promote the change to `exposed` because the owner pin's comparison reads
  `BASE_MS` and folds on both versions somewhere else.
- Use mutation-runtime outcome vocabulary.
