# Fixture: typescript_added_text_expected

Spec: RIPR-SPEC-0243

Additional contract: #21141. Paired with `typescript_added_text_inlined`.

## Given

The edit adds `if (httpOnly) { text += "; HttpOnly"; }` to `serialize`. The test asserts `expect(serialize("a", "b", true)).toBe("a=b; HttpOnly")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding on `text += "; HttpOnly";` is `exposed`: no other line, old or new, holds that text, so the test fails without the added line. The finding on the added `if` stays `weakly_exposed`, because one test that takes the branch does not show what a wrong condition does.
The honesty corpus independently rejects a loss of that credit.

## Must Not

- Credit the added condition because the test sees the added text.
- Say that the shape of the added line is not recognised when the expected value holds its text.
- Infer a runtime mutation result from static evidence.
