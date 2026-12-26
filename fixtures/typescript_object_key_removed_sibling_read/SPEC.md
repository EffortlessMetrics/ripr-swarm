# Fixture: typescript_object_key_removed_sibling_read

Spec: RIPR-SPEC-0243

Additional contract: #18007 (rule 24, key-level edits).

## Given

`settings` returns a one-line object literal, and the edit removes a key: `{ retries: n, mode: "slow", timeout: 5 }` becomes `{ retries: n, mode: "slow" }`. The only test asserts `expect(settings(1).retries).toBe(1)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, not `exposed`: `retries` is listed on both lines with the same value and no spread member can override it, so the assertion reads a field the edit leaves alone and passes on both versions.
The honesty corpus independently rejects promotion, even if the golden report is regenerated.

## Must Not

- Credit a read of an untouched sibling field as a witness of a removed key.
- Infer a runtime mutation result from static evidence.
