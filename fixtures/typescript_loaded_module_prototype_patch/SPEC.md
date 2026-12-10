# Fixture: typescript_loaded_module_prototype_patch

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #18873.

## Given

`src/plugin.ts` imports the class `Cart` and assigns
`Cart.prototype.first`. A Vitest test file imports `Cart`, loads the plugin
with a side-effect import, constructs a `Cart` and asserts the exact result
of `cart.first()`. The edit changes the index the declared `first` body
returns.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`. Once the test file has loaded the plugin,
`cart.first()` runs the patch, so the exact assertion passes on both
versions of the declared body. The member name joins the test file's
replacement names and the method relates to no test of that file (rule 29).

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated. The integration test
`a_patch_that_cannot_reach_the_call_keeps_the_relation` supplies the
controls: a patch of another member, a plugin the test file does not load
and a class the module declares itself keep `exposed`.

## Must Not

- Credit an exact assertion on a method call that a loaded module's
  prototype write replaces as observing the declared body.
- Infer a runtime mutation result from static evidence.
