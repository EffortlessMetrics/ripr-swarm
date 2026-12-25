# Fixture: python_one_element_read_reorder

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same function, and a test that also compares `pairs(3, 5)[0]` with `(3, 5)` (#20425).

## When

The one element of the returned list changes from `(a, b)` to `(b, a)`. The second assertion reads `(5, 3)`, so the test tells the two versions apart.

## Then

One `exposed` finding: a strong assertion reads the order inside the element.

## Must Not

Withhold the credit because another assertion only sums the element. This control bounds the #20425 demotion.
