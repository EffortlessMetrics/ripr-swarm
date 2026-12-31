# Fixture: typescript_wait_for_awaited_payload

Spec: RIPR-SPEC-0243

Additional contract: #21732.

## Given

`src/save.ts` exports `save(draft, onSaved)`, which reports the
outcome through `onSaved`. The edit changes the reported status from `'saved'` to
`'done'`. A Vitest test imports `waitFor` from `@testing-library/react` and
checks `expect(onSaved).toHaveBeenCalledWith('saved')` inside
an awaited `waitFor` callback.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

`waitFor` rejects when its callback never passes, so the payload is the test's
own assertion (RIPR-SPEC-0243 rule 31) and pins the changed call. The finding
reads `exposed`.

## Must Not

- Advise adding the assertion the test already makes.
- Infer a runtime mutation result from static evidence.
