# Fixture: typescript_added_text_inlined

Spec: RIPR-SPEC-0243

Additional contract: #NNNNN. Paired with `typescript_added_text_expected`.

## Given

`serialize` got its flags from the imported `flags(httpOnly)`. The edit writes `if (httpOnly) { text += "; HttpOnly"; }` in its place. The test asserts `expect(serialize("a", "b", true)).toBe("a=b; HttpOnly")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

No finding is `exposed`. `flags` returned the same text, so the test passes on both versions.
The honesty corpus independently rejects credit for it.

## Must Not

- Take text for new when a removed line called another module that may have written it.
- Infer a runtime mutation result from static evidence.
