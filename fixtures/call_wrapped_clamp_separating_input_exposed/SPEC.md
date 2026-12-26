# Fixture: call_wrapped_clamp_separating_input_exposed

Spec: RIPR-SPEC-0197

## Given

Issue #17347, positive control for `invisible_change_call_wrapped_clamp`.
The same `level(n)` to `level(n.min(4))` change, but the related test also
asserts `to_level(5)` exactly, where the argument `level` receives is `4` on
the change and `5` on the baseline.

## When

The exact diff is analyzed.

## Then

The call-wrapper reading claims nothing when the arguments differ, so the
finding keeps its `exposed` reading.

## Must Not

- Withhold credit from a test whose asserted input passes the wrapper a
  different argument on each version.
- Use mutation-runtime outcome vocabulary.
