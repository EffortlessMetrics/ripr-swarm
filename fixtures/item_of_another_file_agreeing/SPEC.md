# Fixture: item_of_another_file_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21792

## Given

`padded` became `n + GAP`, it was `n * GAP`. `GAP` is 2 and stands in `src/limits.rs`. The test asserts the result for 2, which is 4 on both versions.

## When

`cargo xtask fixtures item_of_another_file_agreeing` runs the public diff producer.

## Then

The finding for the returned value reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the assertion because `GAP` is declared in another file. No test tries an input the two versions differ on.
