# Fixture: typescript_vitest_unused_added_default

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21843.

## Given

A Vitest test imports `wait(s, ms)` and calls it once with a number in the
`ms` position, then asserts the exact result. The edit gives `ms` a default
value, `ms = 1000`, on its own signature line. No other file calls `wait`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `reachable_unrevealed`: the one related call passes `5`, so the
added default never applies under the test and the exact assertion passes with
any default, and without one. The finding names the parameter and the call.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated. `unused_default_tests.rs` supplies the
control: a call that omits the argument keeps the verdict.

## Must Not

- Credit an exact assertion on a call that fills the parameter as observing its default.
- Infer a runtime mutation result from static evidence.
