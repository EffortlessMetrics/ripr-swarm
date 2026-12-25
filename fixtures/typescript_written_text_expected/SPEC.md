# Fixture: typescript_written_text_expected

Spec: RIPR-SPEC-0243

Additional contract: #21009. Control for `typescript_written_text_handed_in`.

## Given

`serialize(name, value, opts)` appends `; Path=` and the path when `opts.path` is set. The edit changes that text to `; Route=`. The test asserts `expect(serialize("a", "b", { path: "/x" })).toBe("a=b; Path=/x")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the expected value holds `; Path=`, no other text of the module or the test can supply it, so the changed line wrote it and the assertion fails on the edited code.
The honesty corpus independently rejects a loss of that credit.

## Must Not

- Report the changed line as an unrecognised shape when the expected value shows the text it wrote.
- Infer a runtime mutation result from static evidence.
