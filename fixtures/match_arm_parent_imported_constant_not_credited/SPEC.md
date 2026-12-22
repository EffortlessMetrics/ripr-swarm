# Fixture: match_arm_parent_imported_constant_not_credited

Spec: RIPR-SPEC-0229

## Given

Issue #19659. `pick` matches its `Kind` parameter. The diff changes the
`Kind::Beta` arm from `6` to `7`. The library root imports a constant named
like the variant (`use consts::Beta;`, where `consts.rs` declares
`pub const Beta: Kind = Kind::Alpha;`). The only test lives in `src/tests.rs`,
starts with `use super::*;` and calls `pick(Beta)`. The explicit import wins
over nothing else in scope, so `Beta` is the constant: the call takes the
`Kind::Alpha` arm and never runs the changed one.

## When

```bash
cargo xtask fixtures match_arm_parent_imported_constant_not_credited
```

## Then

The module that the test's `use super::*` names binds `Beta` outside the
scrutinee's enum, so the bare input is not read as the `Beta` variant, the
changed arm is not credited by the name alone, and no finding reads
`exposed`.

```expected-classes
probe:src_lib.rs:match_arm:e101dd80 -> weakly_exposed
```

## Must Not

- Credit a changed arm because a bare test input is spelled like its variant
  when the parent module imports a constant of that name.
- Use mutation-runtime outcome vocabulary.
