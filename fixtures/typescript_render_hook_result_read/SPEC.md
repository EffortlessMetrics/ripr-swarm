# Fixture: typescript_render_hook_result_read

Spec: RIPR-SPEC-0243

Additional contract: #21694.

## Given

`src/useLabel.ts` exports the hook `useLabel`, which returns
`{ label, count }`. The edit changes the label of a saved document from
`'stored'` to `'saved'`. A Vitest test imports `renderHook` from
`@testing-library/react`, renders `useLabel(true)` and asserts
`expect(result.current.label).toBe('saved')`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

`result.current` holds what the callback's one call returned, so the
assertion reads `useLabel(true).label` (RIPR-SPEC-0243 rule 30). It is an
exact assertion on the changed field, and the finding reads `exposed`.

## Must Not

- Read the assertion as observing an unrelated expression.
- Infer a runtime mutation result from static evidence.
