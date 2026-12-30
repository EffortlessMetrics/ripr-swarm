# Fixture: typescript_react_class_component

Spec: RIPR-SPEC-0243

Additional contract: module-entry relations, #20703.

## Given

`Greeting` is a React class component. The test renders `<Greeting />` with
Testing Library's `render` and asserts the text exactly. The changed line is a
text in the class's own `render` method.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The test relates to the changed method through the rendered class. React runs
the method, which ripr does not follow to the assertion, so the finding is
`static_unknown`.

## Must Not

- Take the imported `render(...)` for a call of the class method.
- Blame `compilerOptions.paths` for the missing link.
- Report `exposed`.
