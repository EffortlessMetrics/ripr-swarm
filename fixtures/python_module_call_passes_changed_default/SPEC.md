# Fixture: python_module_call_passes_changed_default

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

Two pytest tests call `clips.clip(...)` through the imported module, one with `width` by position and one by keyword (#20448, seen on click's `wrap_text`).

## When

The default of `width` changes from 78 to 80. Both tests pass their own width, so both pass before and after the edit.

## Then

One `weakly_exposed` finding: verdict row 5 reads a call through a module receiver as it reads a bare call, and the missing check asks for a call without `width`.

```expected-classes
probe:clips.py:python_preview:3d8be999 -> weakly_exposed
```

## Must Not

Credit the exact assertions with the changed default. Before #20448 only a bare `clip(...)` call was read, and the edit was reported as `exposed`.
