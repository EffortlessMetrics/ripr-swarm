# Fixture: javascript_module_value_loaded_module_mocked

Spec: RIPR-SPEC-0243

Additional contract: #17558.

## Given

The same CLI script and edit as `javascript_module_value_loaded_by_require`, but the test file calls `jest.mock("../scripts/cli", ...)` before it loads the script with `require("../scripts/cli")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding for `watch` stays `no_static_path`: the test loads the mock, not the changed module, so the load does not count.
The honesty corpus independently checks the class, even if the golden report is regenerated.

## Must Not

- Treat loading a mocked module as a run of the changed initializer.
- Infer a runtime mutation result from static evidence.
