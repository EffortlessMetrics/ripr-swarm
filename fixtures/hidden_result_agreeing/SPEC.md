# Fixture: hidden_result_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21262

## Given

`first_code` changes `items > 10` to `items >= 10`. The test reads
`first_code(10)` through `.map(|code| code + 1).unwrap_or(11)`, which is 11 on
both versions, so the test passes on both.

## When

`cargo xtask fixtures hidden_result_agreeing` runs the public diff producer.

## Then

Exactly one predicate finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit a changed comparison whose result the closure and the fallback hide, or
drop the finding.
