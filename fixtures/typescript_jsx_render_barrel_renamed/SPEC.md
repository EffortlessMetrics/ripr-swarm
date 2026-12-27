# Fixture: typescript_jsx_render_barrel_renamed

Spec: RIPR-SPEC-0243

Additional contract: #18082.

## Given

`app/src/ui/btn.tsx` exports the React component `Btn`, and
`app/src/ui/index.ts` re-exports it only under another name,
`export { Btn as Button } from './btn';`. The edit changes the loading label
from `'wait'` to `'busy'`. A Vitest `.tsx` test imports `Btn` from the barrel
and renders `<Btn loading />`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The barrel exports nothing named `Btn`, so the test's `Btn` is `undefined`
and the render throws on every run. The test cannot tell the edit apart and
is not related to `Btn`. The finding reads `no_static_path`.

This is the control for `typescript_jsx_render_through_barrel`, where the
barrel forwards `Btn` and the same test relates.

## Must Not

- Relate a JSX render through a barrel that does not export this component under the rendered name.
- Infer a runtime mutation result from static evidence.
