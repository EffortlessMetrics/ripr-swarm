# Fixture: match_arm_selected_untaken_inner_branch_control

Spec: RIPR-SPEC-0229

## Given

Issue #17871. `score` matches `kind`, and the `Kind::A` arm's one-line body
branches on a second parameter. The diff changes the `else` branch from `20`
to `21`:

```rust
Kind::A => if strict { 10 } else { 21 },
```

The related test selects the arm and takes the other branch:

```rust
assert_eq!(score(Kind::A, true), 10);
```

That test passes on the code before and after the diff.

## When

The exact diff is analyzed.

## Then

The input `Kind::A` shows that the arm ran. It does not show that the changed
branch ran, so the arm selection confirms nothing and the `match_arm` finding
reads `weakly_exposed`. This is a static reading of the test's source, not a
run of the test.

```expected-classes
probe:src_lib.rs:match_arm:0770b9ec -> weakly_exposed
probe:src_lib.rs:predicate:72b05fbf -> infection_unknown
```

## Must Not

- Read a selected arm as observing a change in a branch of the arm's body
  that the selecting call may not take.
- Use mutation-runtime outcome vocabulary.

Refs #17871.
