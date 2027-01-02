# Fixture: rust_attribute_edit_not_judged

Spec: RIPR-SPEC-0147

Issue: [#21700](https://github.com/EffortlessMetrics/ripr-swarm/issues/21700)

## Given

A diff edits a `thiserror` `#[error]` message and a `#[serde(rename)]` name.
A test pins the old error message.

## When

```bash
cargo xtask fixtures rust_attribute_edit_not_judged
```

or:

```bash
ripr check --root fixtures/rust_attribute_edit_not_judged/input --diff fixtures/rust_attribute_edit_not_judged/diff.patch --mode fast
```

## Then

`ripr` should report an incomplete analysis with no findings and one
`language_scope_unsupported` limitation, `attribute_change_not_judged`, naming
both attributes and their lines.

## Must Not

- Read the edit as "no changed line is behavior" with a complete analysis.
- Emit a finding, credit a test or offer a repair start for either attribute.
