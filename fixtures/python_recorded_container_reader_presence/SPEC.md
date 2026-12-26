# Fixture: python_recorded_container_reader_presence

Spec: RIPR-SPEC-0238

## Given

Each `Clock` has its own empty list. Its `latest` method returns a slice containing at most the last recorded value.

## When

The edit changes the value that `tick` appends from `n` to `n + 1`. The test checks the return from `tick` and asserts that `latest()` is truthy, is present, and has length one.

## Then

The reader returns `[2]` before the edit and `[3]` afterward. The assertions pass in both revisions. The finding stays `static_unknown` (#16569).

## Must Not

Credit a truthiness, presence or length check of the reader as an observation of the recorded value.
