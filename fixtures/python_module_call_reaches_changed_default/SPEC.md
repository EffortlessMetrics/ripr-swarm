# Fixture: python_module_call_reaches_changed_default

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

One test passes `width` to `clips.clip(...)` and also checks `clips.title(...)`, which calls `clip(text)` without a width (#20448).

## When

The default of `width` changes from 78 to 80. `title` returns 80 characters instead of 78, so the test tells the two versions apart.

## Then

One `exposed` finding: a function of the same module uses the default, and the test checks its result.

```expected-classes
probe:clips.py:python_preview:3d8be999 -> exposed
```

## Must Not

Withhold the credit because every direct call of `clip` passes the width. This control bounds the #20448 demotion.
