# Fixture: typescript_one_line_guard_throw_assertion_never_runs

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #23033.

## Given

The changed line replaces `throw new Error("no");` with
`throw new Error("nope");` behind the unchanged one-line guard
`if (id === "constructor")`. The only exact error
assertion stands under `if (0)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. The assertion never runs, so the test passes on
both versions.

## Must Not

- Credit an assertion that the runner does not reach.
- Infer a runtime mutation result from static evidence.
