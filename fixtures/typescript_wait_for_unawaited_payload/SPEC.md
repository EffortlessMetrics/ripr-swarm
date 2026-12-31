# Fixture: typescript_wait_for_unawaited_payload

Spec: RIPR-SPEC-0243

Additional contract: #21732.

## Given

`src/save.ts` exports `save(draft, onSaved)`, which reports the
outcome through `onSaved`. The edit changes the reported status from `'saved'` to
`'done'`. A Vitest test imports `waitFor` from `@testing-library/react` and
checks `expect(onSaved).toHaveBeenCalledWith('saved')` inside
a `waitFor` callback the test neither awaits nor returns.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The test ends before the polling settles, so the assertion cannot fail it and
no oracle is read from the callback (RIPR-SPEC-0243 rule 31). The finding
does not read `exposed`.

## Must Not

- Credit an assertion nobody waits for.
- Infer a runtime mutation result from static evidence.
