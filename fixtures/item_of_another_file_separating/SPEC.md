# Fixture: item_of_another_file_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21792

## Given

`padded` became `n + GAP`, it was `n * GAP`. `GAP` is 2 and stands in `src/limits.rs`. The test asserts the result for 3, which was 6 and is 5 now.

## When

`cargo xtask fixtures item_of_another_file_separating` runs the public diff producer.

## Then

The finding for the returned value reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away. This assertion fails on the old version.
