# Fixture: struct_argument_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21261

## Given

`boxes` takes `&Cart` and changes `cart.items * 2` to `cart.items + 2`. The test
passes a cart of 5 items, which gives 10 on the old version and 7 on the new
one, so the test fails on the old one.

## When

`cargo xtask fixtures struct_argument_separating` runs the public diff producer.

## Then

Exactly one return value finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold credit from a test whose struct argument tells the versions apart.
