# Fixture: returned_text_agreeing_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20956

## Given

`label` changes `format!("v{}", n * 2)` to `format!("v{}", n + 2)`.
The test asserts `label(2)`. Both versions return `"v4"` there, so the
test passes on both.

## When

`cargo xtask fixtures returned_text_agreeing_input` runs the public diff producer.

## Then

Exactly one return-value finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit a changed text from an exact assertion at an input where both versions
return the same text, or drop the finding.
