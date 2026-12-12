# Fixture: match_arm_declared_variant_earlier_arm_credited

Spec: RIPR-SPEC-0229

## Given

Issue #18857, the credited control. `pick` matches its `Kind` parameter with
an earlier arm `Zero => 1`, where `Zero` is a declared variant of `Kind`
brought in by `use Kind::*;`, and the file declares no constant of that name.
The diff changes the later arm `One(_) => 2` to `One(_) => 5`. The related
test asserts `pick(One(0)) == 2`: the input passes the `Zero` arm and takes
the changed one, so the test fails on the changed version.

## When

```bash
cargo xtask fixtures match_arm_declared_variant_earlier_arm_credited
```

## Then

The earlier `Zero` arm reads as a variant other than `One`, so the input
selects the changed arm and its exact assertion keeps the finding `exposed`.

```expected-classes
probe:src_lib.rs:match_arm:216fe36f -> exposed
```

## Must Not

- Demote a bare variant brought in from its own enum because a constant
  pattern of a CamelCase name is possible elsewhere.
- Use mutation-runtime outcome vocabulary.
