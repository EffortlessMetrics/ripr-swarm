# Fixture: return_value_match_arm_shadow_control

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #18800

## Given

`tax` changes its returned tail from `amount - 9` to `amount - 10`. The test
binds the owner's value to a local named `amount`, then asserts
`assert_eq!(amount, 1)` inside the one `match` arm the test can finish through.
That arm's head `Some(amount)` is a new binding that shadows the owner result,
so the assertion compares the reading, not `tax`.

## When

`cargo xtask fixtures return_value_match_arm_shadow_control` runs the public diff analyzer.

## Then

The `return_value` finding does not read `exposed`: an arm head that binds the
owner result's name never credits the owner result.

```expected-classes
probe:src_lib.rs:return_value:7644a6ca -> reachable_unrevealed
```

## Must Not

- Credit an assertion on an arm's own binding as an observation of the owner.
- Use mutation-runtime outcome vocabulary.
