# Fixture: typescript_mounted_component_barrel

Spec: RIPR-SPEC-0243

Additional contract: heuristic relations, #20701.

## Given

`Badge` is a `defineComponent({...})` object. The test imports it through the
barrel `src/index.ts`, mounts it and asserts the output. The changed line is a
condition in the render function `setup` returns.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The test relates to `Badge` by using its value. ripr does not follow the mount
to the assertion, so the finding is `weakly_exposed` and asks to mount the
component and assert the output.

## Must Not

- Ask for a direct call of the component object.
- Ask for `expect(IMPORTED_CONST)`, which cannot observe `setup`.
- Report `exposed`.
