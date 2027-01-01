# Fixture: typescript_entry_differential_environment_docblock

Spec: RIPR-SPEC-0243

Additional contract: #20723.

## Given

The private `count` gains an arm for counts of 100 or more and is reached only
through the exported `show`. The test file's docblock picks its own
environment, which can replace any global the assertion is read through.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

Both findings stay `static_unknown`: a test file with an environment docblock
earns nothing. The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Credit an assertion made in an environment this reading does not see.
- Infer a runtime mutation result from static evidence.
