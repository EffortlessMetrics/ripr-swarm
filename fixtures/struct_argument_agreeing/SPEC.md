# Fixture: struct_argument_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21261

## Given

`boxes` takes `&Cart` and changes `cart.items * 2` to `cart.items + 2`. The test
passes a cart of 2 items, which gives 4 on both versions, so the test passes on
both.

## When

`cargo xtask fixtures struct_argument_agreeing` runs the public diff producer.

## Then

Exactly one return value finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit a changed sum because the test hands the function a struct, or
drop the finding.
