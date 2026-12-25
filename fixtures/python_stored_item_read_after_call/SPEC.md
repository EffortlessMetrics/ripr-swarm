# Fixture: python_stored_item_read_after_call

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`put` stores `cache["last"] = count` into the dict its caller passes and returns `count`. A test keeps the dict, asserts `put(cache, 3) == 3` and then asserts `cache["last"] == 4`.

## When

The store changes to `count + 1`. The second assertion passes only on the new version.

## Then

One `exposed` finding. This is the control for `python_stored_item_not_in_result`: a test that reads the stored item keeps the credit (#17962).

## Must Not

Withhold credit because the owner's result does not carry the stored value.
