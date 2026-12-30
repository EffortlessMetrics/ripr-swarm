# Fixture: typescript_computed_local_readable_check

Spec: RIPR-SPEC-0027

Additional contract: #22023.

## Given

`side(...parts)` counts `depth` in a loop, and the comparison changes from
`depth >= 0` to `depth > 0`. A table test spreads its input
(`side(...t.input)`), which ripr cannot read. A second test asserts
`expect(side("a", "..")).toBe("outside")`. It fails on the old line and passes
on the new one.

## When

Analyze the change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`. The safe next action lists the second test
(`test/join.test.ts:17`), says that `side` sets `depth` itself, and asks to run
the related tests on both versions before adding one. No repair packet is
ready.

## Must Not

- Name only the table test, or ask to rewrite its expected value.
- Offer a repair that adds the call the second test already makes.
- Read `exposed`: ripr does not know `normalize`, so it does not run the loop
  (#22921).
- Infer a runtime mutation result from static evidence.
