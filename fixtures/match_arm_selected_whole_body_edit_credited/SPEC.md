# Fixture: match_arm_selected_whole_body_edit_credited

Spec: RIPR-SPEC-0229

## Given

Issue #17871, the credited twin of
`match_arm_selected_untaken_inner_branch_control`. The `Kind::A` arm's
one-line body has no branch, and the diff changes its addend from `10` to
`11`:

```rust
Kind::A => bonus + 11,
```

The related test selects the arm and pins its value:

```rust
assert_eq!(score(Kind::A, 3), 14);
```

## When

The exact diff is analyzed.

## Then

Every run of the arm evaluates the changed addend, so the selecting call's
exact assertion observes it and the `match_arm` finding stays `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:0770b9ec -> exposed
```

## Must Not

- Withhold arm credit from a one-line body edit that the selected arm always
  evaluates.
- Use mutation-runtime outcome vocabulary.

Refs #17871.
