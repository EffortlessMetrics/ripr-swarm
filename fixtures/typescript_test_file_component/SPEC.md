# Fixture: typescript_test_file_component

Spec: RIPR-SPEC-0243

Additional contract: components of the test file, #21317.

## Given

`useGreeting` is a hook. The test file declares `Probe`, a component that calls
it, and the test renders `<Probe />` and asserts the text exactly. The changed
line is a text the hook returns.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The test relates to the hook through `Probe`. React runs `Probe`, which ripr
does not follow to the assertion, so the finding is `static_unknown` and names
the component.

## Must Not

- Report `no_static_path` or advise adding a test that calls the hook.
- Report `exposed`.
