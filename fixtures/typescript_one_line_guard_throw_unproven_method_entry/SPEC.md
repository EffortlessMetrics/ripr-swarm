# Fixture: typescript_one_line_guard_throw_unproven_method_entry

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #20478.

## Given

The changed line is `if (id === "constructor") throw new Error("nope");` in
the method `Gate.run`. The only related test calls `new Gate().run("x")`,
which never enters the guard, and pins the old message.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. The braced reading of a one-line guarded throw
may read `exposed` only when a related call of the owner provably enters the
guard. The tested call leaves the guard closed, so the finding says that no
related call reaches the line (#21282).

## Must Not

- Read the exact error assertion on the unentered call as `exposed`.
- Infer a runtime mutation result from static evidence.
