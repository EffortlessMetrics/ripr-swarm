# Fixture: named_input_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #23389

## Given

`price` changes `Plan::Team => seats * 2` to `seats * 3`. The test module holds
`const SEATS: u32 = 2;` and asserts the price of `SEATS` seats. The versions
return 4 and 6, so the test fails on the old one.

## When

`cargo xtask fixtures named_input_separating` runs the public diff producer.

## Then

Exactly one match-arm finding, which reads `exposed`.
RIPR-SPEC-0108 independently pins the class and the finding count.

## Must Not

Take the credit from a test whose named input tells the versions apart.
