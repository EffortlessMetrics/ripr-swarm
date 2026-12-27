# Fixture: match_arm_bare_input_constant_not_credited

Spec: RIPR-SPEC-0229

## Given

Issue #19656. `reason` matches its `Option<u32>` parameter with `Some(_) => 1`
and a fallback `_ => 7`. The diff changes the fallback from `_ => 6` to
`_ => 7`. The only test calls `reason(Zero)`, where `Zero` is a test-side
constant (`const Zero: Option<u32> = Some(0);`), not an enum variant. Rust
passes its value, so the call takes `Some(_)` and never runs the changed arm.

## When

```bash
cargo xtask fixtures match_arm_bare_input_constant_not_credited
```

## Then

The bare input `Zero` is not read as a variant other than `Some`, because an
`Option` scrutinee has no variant of that name. The input is not shown to
select the changed fallback arm, so arm selection does not credit it, and no
finding reads `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:1125efc0 -> weakly_exposed
probe:src_lib.rs:match_arm:2c0edb33 -> weakly_exposed
```

## Must Not

- Read a bare CamelCase test input that names no variant of the scrutinee's
  type as an enum variant, and so rule out the arm it really takes.
- Use mutation-runtime outcome vocabulary.
