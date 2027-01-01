# Fixture: typescript_entry_differential_patched_object_is

Spec: RIPR-SPEC-0243

Additional contract: #20723.

## Given

The private `count` gains an arm for counts of 100 or more and is reached only
through the exported `show`. Another export replaces `Object.is`, and an earlier
test calls it, so `toBe` passes whatever `show` returns.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

Both findings stay `static_unknown`: a module that writes a member of `Object`
is not read. The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Credit a matcher that another test can replace through the module.
- Infer a runtime mutation result from static evidence.
