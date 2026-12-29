# Fixture: python_moved_bound_separating_input

Spec: RIPR-SPEC-0028

Governing issue: #18250.

## Given

`if score >= 70:` becomes `if score >= 71:`. The test calls `grade(70)`
and pins `"pass"`: the old comparison accepts 70 and the new one does not.

## When

`cargo xtask fixtures python_moved_bound_separating_input`

## Then

Exactly one finding, `exposed`. The native run passes on the old line and
stops passing on the new one.

## Must Not

Report `weakly_exposed` for want of a call at the new constant. The
stay-weak case is `python_moved_bound_new_constant_input`.
