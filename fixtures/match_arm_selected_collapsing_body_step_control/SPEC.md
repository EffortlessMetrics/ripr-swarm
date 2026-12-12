# Fixture: match_arm_selected_collapsing_body_step_control

Spec: RIPR-SPEC-0229

## Given

Issue #17871, the value-collapsing sibling. `score` matches `kind`, and the
`Kind::A` arm's one-line body caps its second parameter. The diff changes the
cap from `10` to `11`:

```rust
Kind::A => cap.min(11),
```

The related test selects the arm with a small `cap`:

```rust
assert_eq!(score(Kind::A, 3), 3);
```

`3.min(10)` and `3.min(11)` are both `3`, so that test passes on the code
before and after the diff.

## When

The exact diff is analyzed.

## Then

The input `Kind::A` shows that the arm ran. The changed part sits inside a
`min` call, which can give one value for both versions, so the arm selection
confirms nothing and the `match_arm` finding reads `weakly_exposed`. This is
a static reading of the test's source, not a run of the test.

```expected-classes
probe:src_lib.rs:match_arm:0770b9ec -> weakly_exposed
```

## Must Not

- Read a selected arm as observing a change inside a `min`, `max`,
  saturating or similar step of the arm's body.
- Use mutation-runtime outcome vocabulary.

Refs #17871, #17872.
