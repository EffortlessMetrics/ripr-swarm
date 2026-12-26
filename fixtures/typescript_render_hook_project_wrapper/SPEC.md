# Fixture: typescript_render_hook_project_wrapper

Spec: RIPR-SPEC-0243

Additional contract: #21694.

## Given

The same hook, edit and test as `typescript_render_hook_result_read`, except
that the test imports `renderHook` from the project's own
`src/test-utils.ts`. That function never runs its callback and returns a
fixed `{ result: { current: { label: 'saved' } } }`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

A project function named `renderHook` makes no promise about what
`result.current` holds, so rule 30 does not apply and the assertion keeps
its own spelling. The test passes before and after the edit. The finding
reads `weakly_exposed`.

This is the control for `typescript_render_hook_result_read`.

## Must Not

- Credit `result.current` of a `renderHook` that is not Testing Library's.
- Infer a runtime mutation result from static evidence.
