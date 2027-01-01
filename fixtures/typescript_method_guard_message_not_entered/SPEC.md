# Fixture: typescript_method_guard_message_not_entered

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21125.

## Given

The change edits the message of a `throw` inside `if (id === "constructor")` in the method `Gate.run`.
The only related test asserts `expect(() => new Gate().run("x")).toThrow(/^no$/)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding reads `weakly_exposed`: `"x"` does not enter the guard, so the guard
reader (#8569) withdraws the credit. The reading of lines that run does not run
methods of classes, so it does not call this `reachable_unrevealed` yet.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` fails the same way before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:6a6cc570 -> weakly_exposed
```

## Must Not

- Credit an error matcher for a message the tested call never reaches.
- Infer a runtime mutation result from static evidence.
