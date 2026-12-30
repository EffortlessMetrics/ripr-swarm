# Fixture: typescript_one_line_guard_throw_after_helper_throw

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #20478.

## Given

The changed line is `if (id === "constructor") throw new Error("nope");`.
The statement before it calls `deny()`, which throws `Error("no")`. The only
related test calls `guard("constructor")` and pins the old message.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. The helper throws the pinned message before the
guard runs, so the test passes on both versions.

## Must Not

- Read the exact error assertion as `exposed`.
- Infer a runtime mutation result from static evidence.
