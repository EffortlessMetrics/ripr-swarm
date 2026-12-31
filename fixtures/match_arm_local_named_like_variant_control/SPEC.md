# Fixture: match_arm_local_named_like_variant_control

Spec: RIPR-SPEC-0229

## Given

Issue #21775. The changed arm is `Tone::Alpha`. The only test calls the
function with `Tone::Beta`, held in a mutable local that is spelled like the
changed variant:

```rust
let mut Alpha = Tone::Beta;
let got = rate(Alpha);
assert_eq!(got, 7);
```

## When

```bash
cargo xtask fixtures match_arm_local_named_like_variant_control
```

## Then

The test passes on both versions, so the finding stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:match_arm:2a5c3486 -> weakly_exposed
```

## Must Not

- Read the name of a local as the variant that selects the changed arm.
- Use mutation-runtime outcome vocabulary.
