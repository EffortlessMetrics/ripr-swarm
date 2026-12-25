# Fixture: hidden_result_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21262

## Given

`first_code` changes `items > 10` to `items >= 10`. The test reads
`first_code(10)` through `.map(|code| code + 1).unwrap_or(0)`, which is 0 on the
old version and 11 on the new one, so the test fails on the old one.

## When

`cargo xtask fixtures hidden_result_separating` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold credit from a test whose fallback tells the versions apart.
