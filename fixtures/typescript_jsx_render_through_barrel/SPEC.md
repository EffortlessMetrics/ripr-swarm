# Fixture: typescript_jsx_render_through_barrel

Spec: RIPR-SPEC-0243

Additional contract: #18082.

## Given

`app/src/ui/btn.tsx` exports the React component `Btn`, and
`app/src/ui/index.ts` is a barrel, `export * from './btn';`. The edit changes
the loading label from `'wait'` to `'busy'`. A Vitest `.tsx` test imports
`Btn` from the barrel (`import { Btn } from './ui'`), renders it as JSX and
pins `expect(render(<Btn loading />).container.textContent).toBe('wait')`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The barrel hands the test the component declared in `btn.tsx`, and the JSX
element `<Btn loading />` calls it, as a direct import's render does
(#15295). The test relates to `Btn` through the re-export chain and its exact
assertion reads the rendered label, so the finding reads `exposed`.

The sibling fixture `typescript_jsx_render_barrel_renamed` pins a barrel that
re-exports the component under another name, where the test stays unrelated.
The adapter tests in `tests/jsx_barrel_render_tests.rs` also cover a named
re-export, a barrel with its own same-named component, a mocked barrel and a
shadowing local.

## Must Not

- Relate a JSX render through a barrel that does not export this component under the rendered name.
- Infer a runtime mutation result from static evidence.
