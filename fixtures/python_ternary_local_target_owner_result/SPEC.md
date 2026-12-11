# Fixture: python_ternary_local_target_owner_result

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same `StatusView.get` edit as `python_ternary_local_target_foreign_field`, but the test builds `StatusView(False)` and asserts `view.get(None) == {"status": 500}` (#17644).

## When

The unhealthy branch changes from `500` to `503`, so the test fails on the edit.

## Then

One `exposed` finding through the owner's own result on a bound receiver.

## Must Not

Lose credit for an assertion on the owner's result. This control bounds the #17644 change to the changed-sink token fallback.
