# Fixture: typescript_switched_exit_same_value

Spec: RIPR-SPEC-0243

Additional contract: #21101. Paired with `typescript_switched_exit_past`.

## Given

`withProtocol(input, protocol)` returns `protocol` when `input` is empty and `protocol + input` otherwise. The edit replaces `!input` with `true`. The test asserts `expect(withProtocol("", "https://")).toBe("https://")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`. The tested call takes the guard in both versions and gets the same value, so the assertion passes on the edited code.
The honesty corpus independently rejects a promotion to `exposed`.

## Must Not

- Credit the edit from a call that the guard already caught.
- Infer a runtime mutation result from static evidence.
