# Fixture: match_arm_type_spelled_module_constant_not_credited

Spec: RIPR-SPEC-0229

## Given

Issue #20056. `pick` matches its `Kind` parameter. The diff changes the
`Kind::Beta` arm from `6` to `7`. The library root globs
`names::Kind::*`, where `names.rs` declares a module, not an enum, named
`Kind` that holds `pub const Beta: crate::Kind = crate::Kind::Alpha;`. The
only test lives in `src/tests.rs`, starts with `use super::*;` and calls
`pick(Beta)`. `Beta` is the constant: the call takes the `Kind::Alpha` arm
and never runs the changed one, so the test passes on both versions.

## When

```bash
cargo xtask fixtures match_arm_type_spelled_module_constant_not_credited
```

## Then

The workspace gives the name `Kind` to a module as well, so the glob is not
read as one of the enum's variants. The changed arm is not credited by the
name alone, and no finding reads `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:e101dd80 -> weakly_exposed
```

## Must Not

- Read a CamelCase path segment as a type when the workspace declares a
  module of that name.
- Use mutation-runtime outcome vocabulary.
