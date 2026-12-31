# Fixture: typescript_wrapped_type_edit

Spec: RIPR-SPEC-0027

## Given

- `src/options.ts` declares `defaults` with a type wrapped over three lines.
  The diff adds a key to the key list inside that type, changes the value of
  `wait`, removes `maxWait` and changes the floor in `remaining`.
- A Vitest test pins `remaining`. No test reads `defaults`.

## When

```bash
cargo xtask fixtures typescript_wrapped_type_edit
```

## Then

- The line that only extends the type has no finding.
- The two changed values and the removed `maxWait` keep theirs. The new floor
  in `remaining` is `weakly_exposed`: `10 - 4` is above both floors, so the test
  passes on both versions.

```expected-classes
probe:src_options.ts:typescript_preview:33d11b04 -> no_static_path
probe:src_options.ts:typescript_preview:7006707e -> no_static_path
probe:src_options.ts:typescript_preview:0b486a26 -> weakly_exposed
```

## Must Not

- Ask for a test of a type.
- Drop the finding of a changed value next to the type.
- Use mutation-runtime outcome vocabulary reserved for real mutation execution.
