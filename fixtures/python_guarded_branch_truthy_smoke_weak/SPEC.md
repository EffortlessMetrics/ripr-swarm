# Fixture: python_guarded_branch_truthy_smoke_weak

Spec: RIPR-SPEC-0108

Additional contract: #17393; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

The same guarded edit. The only test asserts the truthiness of the result,
`assert to_bool("on")`.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed` with a smoke oracle: the input enters the
guard, but a bare truthiness check is not a discriminator. The guarded-input
fix for #17393 must not promote this case.

The honesty corpus holds this as a `must_stay_weakly_exposed` control. Its
paired fixture `python_guarded_branch_input_enters_guard_exposed` is the other
half of the case.

## Must Not

- Promote a bare truthiness assertion to an exposing oracle.
- Infer a runtime mutation result from static evidence.
