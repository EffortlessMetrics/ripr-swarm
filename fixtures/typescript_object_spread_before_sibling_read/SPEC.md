# Fixture: typescript_object_spread_before_sibling_read

Spec: RIPR-SPEC-0243

Additional contract: #18007 (rule 24, key-level edits).

## Given

`settings` returns a one-line object literal, and the edit adds a spread member before the only field: `{ retries: n }` becomes `{ ...defaults, retries: n }`, where `defaults` is `{ mode: "slow" }`. The only test asserts `expect(settings(1).retries).toBe(1)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, not `exposed`: `retries` is listed on both lines with the same value and sits after the spread, so the spread cannot override it; the assertion reads a field the edit leaves alone and passes on both versions.
The honesty corpus independently rejects promotion, even if the golden report is regenerated.

## Must Not

- Credit a read of a field listed after a new spread member as a witness of that spread.
- Infer a runtime mutation result from static evidence.
