# Fixture: glob_beside_macro_written_twin

Spec: RIPR-SPEC-0197

## Given

`scale` changed from `n * 3` to `n * 5`. The integration test imports the
owner by glob and calls a macro of a `#[macro_use]` module that writes a
static named `scale` (#21514).

## When

The exact diff is analyzed.

## Then

The written static takes the name from the glob, so the call never reaches
the changed owner and the test passes on both versions. The findings do not
read `exposed`.

## Must Not

- Credit a bare call through a glob import when a local macro writes an item of
  the owner's name beside that import.
