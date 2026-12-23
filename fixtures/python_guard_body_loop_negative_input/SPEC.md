# Fixture: python_guard_body_loop_negative_input

Spec: RIPR-SPEC-0260

## Given

The same edit as `python_guard_body_loop_input`, with a second test that calls
`nth("abcde", -1)`, which enters `if index < 0:` (#18201).

## When

```bash
ripr check --root fixtures/python_guard_body_loop_negative_input/input --diff fixtures/python_guard_body_loop_negative_input/diff.patch
```

## Then

The changed line stays `exposed`: one related input satisfies the guard, so the
edited line runs and the exact-value assertion fails on the edit.

The expected class per finding (read against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_seq.py:python_preview:cd7174ef -> exposed
```

## Must Not

Withhold credit because the loop alone misses the guard; one input that enters
the guard keeps the finding exposed.
