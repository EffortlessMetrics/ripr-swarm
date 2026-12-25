# Fixture: typescript_switched_exit_past

Spec: RIPR-SPEC-0243

Additional contract: #21101. Paired with `typescript_switched_exit_same_value`.

## Given

`withProtocol(input, protocol)` returns `protocol` when `input` is empty and `protocol + input` otherwise. The edit replaces `!input` with `true`. The test asserts `expect(withProtocol("a.com", "https://")).toBe("https://a.com")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`. The edited function returns `https://` for every call, which is not the expected value, so the assertion fails on the edited code.
The honesty corpus independently rejects a loss of that credit.

## Must Not

- Ask for a boundary input when the expected value already shows that the call went past the guard.
- Infer a runtime mutation result from static evidence.
