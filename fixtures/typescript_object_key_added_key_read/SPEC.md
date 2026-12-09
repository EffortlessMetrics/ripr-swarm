# Fixture: typescript_object_key_added_key_read

Spec: RIPR-SPEC-0243

Additional contract: #18007 (rule 24, key-level edits).

## Given

The same edit as `typescript_object_key_added_sibling_read` (a `timeout: 5` key added to the returned literal), but the test asserts the added key: `expect(settings(1).timeout).toBe(5)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the assertion reads the key the edit added. This is the control for the sibling-read fixture.
The honesty corpus independently requires the promotion, even if the golden report is regenerated.

## Must Not

- Lower credit for a read of the key the edit added.
- Infer a runtime mutation result from static evidence.
