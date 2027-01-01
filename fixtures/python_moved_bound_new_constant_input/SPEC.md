# Fixture: python_moved_bound_new_constant_input

Spec: RIPR-SPEC-0028

Governing issue: #18250.

## Given

`if score >= 70:` becomes `if score >= 71:`. The only test calls
`grade(71)`, an input both comparisons accept.

## When

`cargo xtask fixtures python_moved_bound_new_constant_input`

## Then

Exactly one finding, `weakly_exposed`. The missing input it names is
`score == 70`, the one value the old and the new comparison treat
differently. The native run passes on the old and on the new line.

## Must Not

Report `exposed`, or name `score == 71` as the missing input. The control is
`python_moved_bound_separating_input`.
