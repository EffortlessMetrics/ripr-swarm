# Fixture: typescript_entry_differential_unselected_file

Spec: RIPR-SPEC-0243

Additional contract: #20723.

## Given

The private `count` gains an arm for counts of 100 or more and is reached only
through the exported `show`. The one test asserts the exact string for 100, and
the runner's `include` does not select its file, so it never runs.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

Both findings stay `static_unknown`: a test file the runner does not select is
under a conditional-registration marker, and the differential reading of the
module refuses it. The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Credit an assertion in a test file the runner does not select.
- Infer a runtime mutation result from static evidence.
