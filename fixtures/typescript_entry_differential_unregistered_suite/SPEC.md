# Fixture: typescript_entry_differential_unregistered_suite

Spec: RIPR-SPEC-0243

Additional contract: #20723.

## Given

The private `count` gains an arm for counts of 100 or more and is reached only
through the exported `show`. The one test asserts the new string exactly, but
its `describe` body returns before registering it unless an environment
variable is set.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

Both findings stay `static_unknown`: the test may not run, so the differential
reading of the module credits neither line. The honesty corpus independently
rejects promotion to `exposed`, even if the golden report is regenerated.

## Must Not

- Credit an assertion whose registration a `return` can skip.
- Infer a runtime mutation result from static evidence.
