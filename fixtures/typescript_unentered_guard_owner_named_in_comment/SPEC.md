# Fixture: typescript_unentered_guard_owner_named_in_comment

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #20478.

## Given

The changed line is the `throw` inside `if (id === "constructor")` of
`guard(id)`. A comment in the module names the owner. The only related test
calls `guard("x")` and pins the old message.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: no related test call enters the guard. A
comment cannot call the owner again, so it does not stop the guard-entry rule
from reading the calls.

## Must Not

- Read the exact error assertion on the unentered call as `exposed`.
- Infer a runtime mutation result from static evidence.
