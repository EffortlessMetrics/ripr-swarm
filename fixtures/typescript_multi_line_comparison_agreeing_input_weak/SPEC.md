# Fixture: typescript_multi_line_comparison_agreeing_input_weak

Spec: RIPR-SPEC-0108

Additional contract: #17361; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

The same comparison change (`a > 1` to `a >= 1`) with the `return` on its own
line. The Vitest test asserts only `expect(f(5)).toBe(true)`. Old and new both
return `true` at `5`; only `a == 1` tells them apart.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed`: the test reaches the owner with a strong
oracle, but no observed input discriminates the changed boundary. #17361
tracks the one-line spelling of this function, which reads `exposed` today;
when it is fixed it should read the same as this fixture.

The honesty corpus holds this as a `must_stay_weakly_exposed` control. Its
paired fixture `typescript_one_line_comparison_boundary_input_exposed` is the
other half of the case.

## Must Not

- Promote the finding to `exposed` because an exact assertion exists at an input where old and new agree.
- Infer a runtime mutation result from static evidence.
