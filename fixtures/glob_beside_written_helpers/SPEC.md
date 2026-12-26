# Fixture: glob_beside_written_helpers

Spec: RIPR-SPEC-0197

## Given

`scale` changed from `n * 3` to `n * 5`. The integration test imports the
owner by glob, pastes a file with `include!` and calls a macro of a
`#[macro_use]` module; both declare helpers of other names (#21514).

## When

The exact diff is analyzed.

## Then

Nothing beside the import takes the owner's name, so the call still reaches
`scale`. The findings keep their `exposed` reading.

## Must Not

- Refuse a bare call through a glob import only because an `include!` or a
  local macro call stands beside that import.
