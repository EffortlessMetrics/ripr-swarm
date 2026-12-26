# Fixture: typescript_entry_differential_other_branch

Spec: RIPR-SPEC-0243

Additional contract: #20723.

## Given

The private `count` gains an arm for counts of 100 or more and is reached only
through the exported `show`. The tests assert exact strings from `show`: one
passes 100 on the `long` branch, which never calls `count`, and one passes 3,
which does not enter the new arm.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

Both findings stay `static_unknown`. No asserted input gives a different result
when the arm is taken back, so the differential reading of the module credits
neither. The honesty corpus independently rejects promotion to `exposed`, even
if the golden report is regenerated.

## Must Not

- Credit an exact oracle on `show` because the module can be evaluated.
- Infer a runtime mutation result from static evidence.
