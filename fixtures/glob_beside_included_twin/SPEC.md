# Fixture: glob_beside_included_twin

Spec: RIPR-SPEC-0197

## Given

`scale` changed from `n * 3` to `n * 5`. The integration test imports the
owner by glob and pastes a file that declares another `scale` with
`include!` (#21514).

## When

The exact diff is analyzed.

## Then

The pasted function takes the name from the glob, so the call never reaches
the changed owner and the test passes on both versions. The findings do not
read `exposed`.

## Must Not

- Credit a bare call through a glob import when a pasted file declares an item
  of the owner's name beside that import.
