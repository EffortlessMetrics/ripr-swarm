# Fixture: typescript_method_guard_message_entered_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21125.

## Given

The change edits the message of a `throw` inside `if (id === "constructor")` in the method `Gate.run`.
The only related test asserts `expect(() => new Gate().run("constructor")).toThrow(/^no$/)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding keeps `exposed`: the call enters the guard and the matcher pins the whole message.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:6a6cc570 -> exposed
```

## Must Not

- Withdraw credit when the tested call enters the guard.
- Infer a runtime mutation result from static evidence.
