# Fixture: typescript_loop_local_constant_write

Spec: RIPR-SPEC-0098

Additional contract: #20851.

## Given

`countBeforeClose(text)` counts commas and stops counting once a `]` was read: a branch of its loop sets the local `closed`. The edit changes the written constant from `true` to `false`. The only test asserts `expect(countBeforeClose("a,b,c]")).toBe(2)`; no comma follows the bracket, so the written value never matters.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The field finding is `weakly_exposed`, never `exposed`: the exact assertion holds on both versions. The limitation names `closed` and asks for an input whose result differs only when the branch runs.
The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Credit an exact assertion on the owner's result for a constant written to a local in a branch of a loop, unless the result can only come from that write.
- Infer a runtime mutation result from static evidence.
