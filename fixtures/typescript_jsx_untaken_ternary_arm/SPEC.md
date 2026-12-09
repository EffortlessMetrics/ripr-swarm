# Fixture: typescript_jsx_untaken_ternary_arm

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

Additional contract: #18263.

## Given

`app/src/ui/btn.tsx` exports the React component
`Btn = ({ loading }) => <button>{loading ? 'busy' : 'go'}</button>`. The edit
changes the loading label from `'wait'` to `'busy'`. The only related Vitest
`.tsx` test renders `<Btn />` with no props and pins
`expect(render(<Btn />).container.textContent).toBe('go')`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The render leaves `loading` `undefined`, so the changed consequent never runs
under the test and the exact assertion on `'go'` passes on both versions (a
real Vitest run passes before and after the edit). The finding reads
`reachable_unrevealed` with infection `no` (`branch_not_entered`), naming the
observed `<Btn />` render.

The sibling fixture `typescript_jsx_selected_ternary_arm_exposed` renders
`<Btn loading />`, selects the changed arm and stays `exposed`.

## Must Not

- Read the finding as `exposed`, or emit a repair packet for it.
- Infer a runtime mutation result from static evidence.
