# Fixture: named_input_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #23389

## Given

`price` changes `Plan::Team => seats * 2` to `seats * 3`. The test module holds
`const SEATS: u32 = 0;` and asserts the price of `SEATS` seats. Both versions
return 0, so the test passes on both.

## When

`cargo xtask fixtures named_input_agreeing` runs the public diff producer.

## Then

Exactly one match-arm finding, which reads `weakly_exposed`.
RIPR-SPEC-0108 independently pins the class and the finding count.

## Must Not

Credit a changed arm from an exact assertion whose named input gives one value
on both versions, or drop the finding.
