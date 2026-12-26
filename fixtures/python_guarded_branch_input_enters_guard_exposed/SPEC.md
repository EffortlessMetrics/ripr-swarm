# Fixture: python_guarded_branch_input_enters_guard_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17393; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

`to_bool(val)` lowercases a string input inside `if isinstance(val, str):`;
the edit changes `val.lower()` to `val.upper()`. The pytest test asserts
`assert to_bool("ON") is True`, a string input that enters the guard and whose
result changes.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`. #17393 tracks an error oracle on `to_bool([])`, an
input the guard excludes, which reads `exposed` today. A fix must keep this
control, whose input satisfies the guard, exposed.

The honesty corpus holds this as a `must_stay_exposed` control. Its paired
fixture `python_guarded_branch_truthy_smoke_weak` is the other half of the
case.

## Must Not

- Refuse credit for an exact assertion whose input enters the guarded branch.
- Infer a runtime mutation result from static evidence.
