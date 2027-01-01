# Fixture: python_changed_kwargs_key_no_call_passes

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

One pytest test calls `shift(1)` and `shift(1, unit="px")` with exact results (#20684, seen on toolz's `diff`).

## When

The key of `kwargs.get('pad', 0)` changes to `'margin'`. No call passes `pad` or `margin`, so both versions return the fallback and the test passes before and after the edit.

## Then

One `weakly_exposed` finding whose missing check asks for a call with the keyword `pad` or `margin`.

## Must Not

Credit the exact assertions with the changed key. Before #20684 the edit was reported as `exposed`.
