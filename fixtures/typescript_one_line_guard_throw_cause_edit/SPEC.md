# Fixture: typescript_one_line_guard_throw_cause_edit

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #20478.

## Given

The changed line is `if (id === "constructor") throw new Error("no", { cause: 2 });`
and only the `cause` changed. The only related test calls
`guard("constructor")` and pins the message.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. A message pin cannot observe `cause`, so the
test passes on both versions.

## Must Not

- Read the exact error assertion as `exposed`.
- Infer a runtime mutation result from static evidence.
