# Fixture: returned_text_separating_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20956

## Given

`label` changes `format!("v{}", n * 2)` to `format!("v{}", n + 2)`.
The test asserts `label(5)`. The old version returns `"v10"` there and the
new one `"v7"`, so the test fails on the old version.

## When

`cargo xtask fixtures returned_text_separating_input` runs the public diff producer.

## Then

Exactly one return-value finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold the credit of an assertion at an input where the versions differ.
