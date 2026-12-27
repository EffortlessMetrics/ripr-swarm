# Fixture: javascript_module_value_loaded_by_require

Spec: RIPR-SPEC-0243

Additional contract: #17558.

## Given

`src/scripts/cli.js` is a CLI script: the module-scope `const watch` is built from `process.argv` and passed to `require("../runner").run(...)` when the module loads. The edit replaces one condition of `watch` with `true`. The Jest test mocks `../runner`, loads the script with `require("../scripts/cli")` inside the test body, and asserts what `run` was called with. No test names `watch`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding for `watch` is `static_unknown`, not `no_static_path`. The test runs the changed initializer by loading its module, and the adapter does not follow code that runs at load into the test's assertions, so the empty relation set is not a confident negative. The limitation names the value, the test and the `require(...)` call.
The honesty corpus independently checks the class, even if the golden report is regenerated.

## Must Not

- Report `no_static_path` for a module-scope value whose module a test loads for its side effect.
- Credit the load as `exposed` or `weakly_exposed`: the run at load is not traced.
- Infer a runtime mutation result from static evidence.
