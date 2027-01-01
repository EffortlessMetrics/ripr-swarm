# Fixture: python_import_time_helper_main_guard

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The negative control for `python_import_time_helper_reach` (#18964): the
same module, but the only calls of the registration helper `_irregular`
sit under `if __name__ == "__main__":`, which does not run when a test
imports the module. The test imports `pluralize` from `src.mini` and
asserts its result; no test calls `_irregular` itself.

## When

```bash
ripr check \
  --root fixtures/python_import_time_helper_main_guard/input \
  --diff fixtures/python_import_time_helper_main_guard/diff.patch \
  --mode fast
```

## Then

No import-time caller relation is read from the guarded calls, so the
finding keeps `no_static_path` and names no `helper_owner_call` evidence.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_mini.py:python_preview:cf49ffec -> no_static_path
```

## Must Not

- Relate the test to the helper through a call that runs only when the
  module is executed as a script.
- Claim a runtime mutation outcome from static evidence.
