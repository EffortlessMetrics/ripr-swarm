# Fixture: rust_effect_observer_fresh_literal_operands

Spec: RIPR-SPEC-0228

## Given

`Bag::add` pushes its argument onto `self.items`. Each test runs `c.add(20)`
and then builds a second bag from literals (`let other = Bag { items:
vec![20] };`).

## When

The test compares that second bag, formatted field to formatted literal
(`assert_eq!(format!("{:?}", other.items), format!("{:?}", vec![20]))`) or
whole value to a struct literal (`assert_eq!(other, Bag { items: vec![20] })`).

## Then

Neither operand is the receiver the owner ran on, so the comparison passes on
both versions of the push. The whole-object effect observer does not credit
it, and both findings stay below `exposed` (#20020). The third test moves the
first comparison into a same-file helper whose parameter is bound to the
fresh bag at its only call; it reads the same way (#20024).

## Must Not

- Credit a whole-object comparison of values no owner call wrote.
- Read a same-typed struct literal as the receiver the test ran the owner on.
