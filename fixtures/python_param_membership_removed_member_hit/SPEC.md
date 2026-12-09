# Fixture: python_param_membership_removed_member_hit

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`disabled(value)` returns `value.casefold() in {...}` on its parameter, and a parametrized test passes `"1"`, `"true"` and `"y"` (#17643 control).

## When

`"y"` is removed from the set, so the `"y"` case fails on the edit.

## Then

One `exposed` finding: a strong related call passes the removed member.

## Must Not

Withhold credit from a parameter subject whose removed member a test passes. This control bounds the #17643 change to locals the owner computes.
