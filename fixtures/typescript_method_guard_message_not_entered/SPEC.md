# Fixture: typescript_method_guard_message_not_entered

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21125.

## Given

The change edits the message of a `throw` inside `if (id === "constructor")` in the method `Gate.run`.
The only related test asserts `expect(() => new Gate().run("x")).toThrow(/^no$/)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding reads `reachable_unrevealed`: `"x"` does not enter the guard, so the changed `throw` never runs.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` fails the same way before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:6a6cc570 -> reachable_unrevealed
```

## Must Not

- Credit an error matcher for a message the tested call never reaches.
- Infer a runtime mutation result from static evidence.
