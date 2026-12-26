# Fixture: match_arm_selected_kept_value_branch_control

Spec: RIPR-SPEC-0229

## Given

Issue #19182. `score` matches `kind`, and the diff rewrites the `Kind::A`
arm's whole one-line body from `7` to a branch that keeps `7` on one side:

```rust
Kind::A => if strict { 7 } else { 21 },
```

The related test selects the arm and takes the branch that kept the old
value:

```rust
assert_eq!(score(Kind::A, true), 7);
```

That test passes on the code before and after the diff.

## When

The exact diff is analyzed.

## Then

The input `Kind::A` shows that the arm ran. The new body returns the old
value on the runs that take the kept branch, so the arm selection confirms
nothing and the `match_arm` finding reads `weakly_exposed`. This is a static
reading of the test's source, not a run of the test.

```expected-classes
probe:src_lib.rs:match_arm:0770b9ec -> weakly_exposed
probe:src_lib.rs:predicate:72b05fbf -> infection_unknown
```

## Must Not

- Read a selected arm as observing a whole-body rewrite when the old body
  reappears whole in a branch of the new body that the selecting call may
  take.
- Use mutation-runtime outcome vocabulary.

Refs #19182.
