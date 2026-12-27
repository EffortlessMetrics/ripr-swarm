# Fixture: module_const_clamp_variable_argument_unpinned

Spec: RIPR-SPEC-0197

## Given

Issue #19662, review of PR #19690. The `.min(5_000)` clamp over a
`BASE_MS`-based value of `module_const_clamp_separating_input_exposed`, but the
related test calls `delay_ms(n)` in a table loop over the inputs 0 and 1, where
both versions return 100 and 200. The both-versions comparison does not read a
loop binding, so it cannot show that this call separates the versions. (A
`let n = 1;` argument is read since #19691 and is lowered by the
every-assertion reading before the pin is asked.)

## When

The exact diff is analyzed.

## Then

The return-value finding stays `weakly_exposed`. A comparison built by
reading a module constant is the only thing that admits this owner pin past
the collapsing-step rule, so it credits a call only where it evaluates both
versions and they differ. A call it cannot evaluate stays unpinned, as it was
before the constant was read. The test passes on the code before and after the
change.

## Must Not

- Promote the change to `exposed` because the owner pin's comparison reads
  `BASE_MS` and folds on both versions somewhere else.
- Use mutation-runtime outcome vocabulary.
