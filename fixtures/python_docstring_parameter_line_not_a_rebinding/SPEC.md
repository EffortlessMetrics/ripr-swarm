# Fixture: python_docstring_parameter_line_not_a_rebinding

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

A function whose NumPy-style docstring holds the line `depth : Optional[int]`, and one test that passes `depth=2` (#20731, seen on flatten-dict).

## When

The condition `depth < 1` becomes `depth < 0`. Only `depth == 0` tells the versions apart, and no test passes it.

## Then

One `weakly_exposed` finding that names the boundary input, as without the docstring line.

## Must Not

Read the docstring line as an assignment to `depth`. Before #20731 the edit was reported as `exposed`.
