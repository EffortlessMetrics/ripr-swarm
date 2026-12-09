# Fixture: python_owner_other_attribute_assigned

Spec: RIPR-SPEC-0238

Governing issue: #17969.

## Given

The test of the changed `A.make` assigns `a.label`, an attribute with
another name, and then asserts on `a.make(2)`. The asserted call runs the
real method.

## When

`cargo xtask fixtures python_owner_other_attribute_assigned`

## Then

Exactly one finding, `exposed`. The native run passes on the old `A.make`
and stops passing on the new one.

## Must Not

Report the `mocked_module` limit: no statement replaces `A.make`. The
stand-in case is `python_owner_attribute_stand_in`.
