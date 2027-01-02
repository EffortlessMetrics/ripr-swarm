# Fixture: python_changed_kwargs_key_a_call_passes

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The same function, and a test that also checks `shift(1, pad=2) == 3` (#20684).

## When

The key of `kwargs.get('pad', 0)` changes to `'margin'`. The call with `pad=2` returns 1 instead of 3, so the test tells the two versions apart.

## Then

One `exposed` finding: a strong call supplies the old key.

## Must Not

Withhold the credit because another call leaves the key out. This control bounds the #20684 demotion.
