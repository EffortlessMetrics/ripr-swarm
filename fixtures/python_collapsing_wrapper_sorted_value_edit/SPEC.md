# Fixture: python_collapsing_wrapper_sorted_value_edit

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same `sorted(f(2)) == [1, 2]` assertion as `python_collapsing_wrapper_sorted_reorder` (#17968).

## When

The edit changes an element value (`[n, 1]` to `[n, 3]`), which the sorted result does show.

## Then

One `exposed` finding: the wrapper collapses only order, so an element-value edit keeps its credit.

## Must Not

Treat every `sorted(...)` wrapper as invisible to the edit. This control bounds the #17968 demotion to the edit kind the wrapper collapses.
