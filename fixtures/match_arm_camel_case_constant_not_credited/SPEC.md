# Fixture: match_arm_camel_case_constant_not_credited

Spec: RIPR-SPEC-0229

## Given

Issue #18857. `pick` matches its `Option<u32>` parameter with an earlier arm
`Zero => 1`, where `Zero` is a CamelCase constant
(`const Zero: Option<u32> = Some(0);`), not an enum variant. Rust compares
such a pattern by value, so `Zero` takes `Some(0)`. The diff changes the later
arm `Some(_) => 2` to `Some(_) => 5`. The related test asserts
`pick(Some(0)) == 1`: the input takes the `Zero` arm on both versions, so the
test passes before and after the change.

## When

```bash
cargo xtask fixtures match_arm_camel_case_constant_not_credited
```

## Then

The earlier `Zero` arm is not read as a variant other than `Some`, because the
owner's file declares a constant of that name. The input is not shown to pass
it, so arm selection does not credit the changed `Some(_)` arm, and no finding
reads `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:5d462477 -> weakly_exposed
probe:src_lib.rs:match_arm:73210d50 -> weakly_exposed
probe:src_lib.rs:return_value:7c81c3cf -> weakly_exposed
```

## Must Not

- Read a bare CamelCase name that a constant in scope may bind as an enum
  variant, and so rule out an earlier arm the input takes.
- Use mutation-runtime outcome vocabulary.
