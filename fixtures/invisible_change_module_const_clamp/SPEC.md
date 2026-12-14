# Fixture: invisible_change_module_const_clamp

Spec: RIPR-SPEC-0197

## Given

Issue #17347. `delay_ms` returns `BASE_MS * 2u64.pow(attempt)`, where
`BASE_MS` is a module-level `const BASE_MS: u64 = 100;`, and the diff wraps it
in `.min(5_000)`. The related test asserts `delay_ms(0)` and `delay_ms(2)`
exactly. At both inputs the value (100, 400) is below the clamp, so the test
passes on each version.

## When

The exact diff is analyzed.

## Then

The return-value finding is not `exposed`. The module integer constant is read
as its literal, both versions fold at each asserted input to the same value,
and the finding stays `weakly_exposed`.

## Must Not

- Promote the change to `exposed` because the owner names a constant the fold
  does not read on its own.
- Use mutation-runtime outcome vocabulary.

## Interaction with #18209

Since #18209 the collapsing `.min(..)` step also leaves the owner pin
unconfirmed, so the assertion stage reads `weak` and the "why" line names the
unobserved changed value. The module-constant reading still decides the
infection stage: with it disabled, infection reads `yes` instead of `weak`.
