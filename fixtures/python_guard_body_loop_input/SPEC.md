# Fixture: python_guard_body_loop_input

Spec: RIPR-SPEC-0260

## Given

`nth` rewrites a negative `index` inside `if index < 0:`. The diff changes that
line from `index += n` to `index = n`. The only test loops over
`enumerate("abcde")` and passes each non-negative position, so the guard body
never runs under the test and the assertion passes under both versions
(#18201).

## When

```bash
ripr check --root fixtures/python_guard_body_loop_input/input --diff fixtures/python_guard_body_loop_input/diff.patch
```

## Then

The changed line is `weakly_exposed`: the loop target `i` is read as the closed
literal sequence `0..4`, every value leaves `index < 0` false, and the exact
oracle never sees the edited line run.

The expected class per finding (read against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_seq.py:python_preview:cd7174ef -> weakly_exposed
```

## Must Not

Credit the exact-value assertion as discriminating a line no observed input
enters, or read a loop whose target is rebound, whose sequence is not a
closed literal, or whose values include a negative.
