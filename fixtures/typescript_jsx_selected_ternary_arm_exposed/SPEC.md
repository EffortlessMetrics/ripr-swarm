# Fixture: typescript_jsx_selected_ternary_arm_exposed

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Additional contract: #18263 (control).

## Given

The component and edit of `typescript_jsx_untaken_ternary_arm`: `Btn`'s
`{loading ? 'wait' : 'go'}` becomes `{loading ? 'busy' : 'go'}`. The related
Vitest `.tsx` test renders `<Btn loading />` and pins
`expect(render(<Btn loading />).container.textContent).toBe('wait')`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The bare `loading` attribute is `true`, so the render selects the changed
arm and the exact assertion reads the changed label (a real Vitest run passes
before the edit and fails after it). The untaken-arm reading does not apply
and the finding stays `exposed`.

## Must Not

- Withdraw credit from a render that selects the changed arm.
- Infer a runtime mutation result from static evidence.
