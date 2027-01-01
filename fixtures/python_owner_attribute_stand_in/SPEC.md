# Fixture: python_owner_attribute_stand_in

Spec: RIPR-SPEC-0238

Governing issue: #17969.

## Given

The only test of the changed `price` assigns a `MagicMock` to `m.price`
and then asserts on `m.price(2)`. The asserted call runs the stand-in.

## When

`cargo xtask fixtures python_owner_attribute_stand_in`

## Then

Exactly one finding, `static_unknown`, with the `mocked_module` static
limit. The native run passes on the old and on the new `price`.

## Must Not

Report `exposed`: the test never runs the changed function. The control is
`python_owner_other_attribute_assigned`.
