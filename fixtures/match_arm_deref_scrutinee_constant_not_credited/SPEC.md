# Fixture: match_arm_deref_scrutinee_constant_not_credited

Spec: RIPR-SPEC-0229

## Given

Issue #19663. `pick` matches its `&Kind` parameter through a dereference
(`match *kind`). The diff changes the `Kind::Beta` arm from `6` to `7`. The
only test calls `pick(&Beta)`, where `Beta` is a test-side constant
(`const Beta: Kind = Kind::Alpha;`), not the variant. Rust passes the
constant's value, so the call takes the `Kind::Alpha` arm and never runs the
changed one.

## When

```bash
cargo xtask fixtures match_arm_deref_scrutinee_constant_not_credited
```

## Then

The dereferenced parameter scrutinee is selected like a plain parameter. The
borrowed input `&Beta` names a constant the test file declares, so it is not
read as the `Beta` variant, the changed arm is not credited by the name
alone, and no finding reads `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:e101dd80 -> weakly_exposed
```

## Must Not

- Credit a changed arm of a dereferenced parameter `match` because the
  variant's name appears in the assertion as a word.
- Use mutation-runtime outcome vocabulary.
