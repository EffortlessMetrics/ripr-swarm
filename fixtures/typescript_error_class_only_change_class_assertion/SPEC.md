# Fixture: typescript_error_class_only_change_class_assertion

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17989.

## Given

An owner throws `new RangeError("negative value")` for a negative input.
The change swaps only the class: `new TypeError("negative value")`. The
only test asserts the class, `expect(() => check(-1)).toThrow(RangeError)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The error-path finding is `exposed` and the test's oracle reads
`exact_error_variant` / strong: the pinned class is constructed on the old
line only. This is the control for
`typescript_error_class_only_change_message_assertion`, where the same
change under a message-only assertion reads `weakly_exposed`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2, node 22): this test exits 0 on the old line and exits 1 on the new
line.

The honesty corpus independently requires this control to stay `exposed`.

## Must Not

- Withhold credit from a class assertion when the thrown class changes.
- Infer a runtime mutation result from static evidence.
