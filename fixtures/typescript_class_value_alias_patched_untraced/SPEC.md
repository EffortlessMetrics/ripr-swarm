# Fixture: typescript_class_value_alias_patched_untraced

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20687.

## Given

The changed line turns `return v * 2;` into `return v * 3;` in
the static `BoxImpl.twice`, published as `export const Box = BoxImpl;`. The test calls
`Box.twice(2)` and expects `4`, and a module the test
loads replaces `twice` through an import of the bundler alias `@box`, which
ripr does not resolve.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `no_static_path` finding. The test runs the replacement, so it passes on
both versions.

## Must Not

- Relate the test through the alias or read the change as `exposed`.
- Infer a runtime mutation result from static evidence.
