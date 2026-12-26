# Fixture: python_changed_local_read_before_rebind

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`respond` stores `code = 20`, copies it with `first = code`, then rebinds `code = 7` and returns `{"stable": code, "first": first}`. A test asserts `response["first"] == 21`.

## When

The first store changes to `code = 21`. `first` carries the changed value into the result.

## Then

One `exposed` finding. This is the control for `python_changed_local_rebound_before_read`: a read before the rebinding keeps the result credit (#18742).

## Must Not

Withhold credit because a rebinding of `code` follows the changed store.
