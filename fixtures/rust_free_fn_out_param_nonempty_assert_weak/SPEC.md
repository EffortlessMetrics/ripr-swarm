# Fixture: rust_free_fn_out_param_nonempty_assert_weak

Spec: RIPR-SPEC-0108

Additional contract: #17496; #17412 (real-repo honesty pairs, batch 2).

## Given

A free function `fill(n, out: &mut Vec<u32>)` pushes `n + 1`; the edit pushes
`n + 2`. The test only asserts `assert!(!v.is_empty())`.

## When

Analyze the committed change in `diff.patch`.

## Then

Both findings are `weakly_exposed`: the assertion cannot tell `5` from `6`.
Extending out-parameter credit to free functions for #17496 must not promote
this case.

The honesty corpus holds this as a `must_stay_weakly_exposed` control. Its
paired fixture `rust_method_out_param_exact_assert_exposed` is the other half
of the case.

## Must Not

- Promote a non-emptiness check to an exact discriminator.
- Infer a runtime mutation result from static evidence.
