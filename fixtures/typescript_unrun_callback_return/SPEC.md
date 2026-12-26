# Fixture: typescript_unrun_callback_return

Spec: RIPR-SPEC-0246

Additional contract: #20152.

## Given

`pick` returns `s.split(',').filter(Boolean).map(...)`, and the callback's
`return a ? a : 'z';` becomes `return a;`. The only test calls `pick('', '')`,
where `filter(Boolean)` leaves nothing, and expects `[]`. Both versions
return `[]`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed` and says the related tests never run the
callback. It is never `exposed`. The honesty corpus independently rejects
promotion to `exposed`, even if the golden report is regenerated.

## Must Not

- Read the callback's `return` as the owner's own unconditional `return`.
- Credit the exact `[]` assertion for code that did not run.
- Infer a runtime mutation result from static evidence.
