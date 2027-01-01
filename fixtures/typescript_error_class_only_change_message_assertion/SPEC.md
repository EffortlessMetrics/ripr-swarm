# Fixture: typescript_error_class_only_change_message_assertion

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17989.

## Given

An owner throws `new RangeError("negative value")` for a negative input.
The change swaps only the class: `new TypeError("negative value")`. The
only test asserts the message text,
`expect(() => check(-1)).toThrow("negative value")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The error-path finding is `weakly_exposed` and the test's oracle reads
`broad_error` / weak (RIPR-SPEC-0243 rule 4): a string payload is matched
against the message, and both versions of the line carry the same message
for the same call. Only a check of the class tells the two versions apart.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2, node 22): this test exits 0 on the old line and exits 0 on the new
line.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Read a message-only assertion as an exact error check for a change that
  leaves the message the same.
- Infer a runtime mutation result from static evidence.
