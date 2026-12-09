# Fixture: typescript_vitest_unused_method_default

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #16970.

## Given

A Vitest test constructs a `Counter` and calls its method
`inc(by: number = 1)` once as `c.inc(1)`, then asserts the exact result. The
edit changes only the default value of `by` to `2`. No other file calls
`inc`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`: the only call passes a number at the defaulted
position, so the changed default never applies under the tests and the exact
assertion passes on both versions. A class method reads the same way as the
plain function in `typescript_vitest_unused_default_parameter`: its receiver
calls (`c.inc(1)`) are the calls whose arguments must fill the position. The
finding names the parameter and the observed call arguments.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated. The adapter test
`a_method_default_every_call_fills_is_not_exposed` supplies the controls: a
receiver call that omits the argument or passes `undefined` keeps `exposed`.

## Must Not

- Credit an exact assertion on a method call that fills the parameter as
  observing its default.
- Infer a runtime mutation result from static evidence.
