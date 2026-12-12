# Fixture: python_import_time_helper_reach

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

A Python module `src/mini.py` defines a registration helper
`_irregular(singular, plural)` that fills the module table `PLURALS`, and
`pluralize(word)`, which reads that table. The helper's only callers are two
statements written directly in the module body
(`_irregular("person", "people")`), so it runs whenever the module is
imported. The only test imports `pluralize` from `src.mini` and asserts
`pluralize("person") == "people"`; no test calls `_irregular` itself
(#18964, reduced from inflection's `_irregular`).

## When

The registered pair changes from `(singular, plural)` to
`(singular, singular)`:

```bash
ripr check \
  --root fixtures/python_import_time_helper_reach/input \
  --diff fixtures/python_import_time_helper_reach/diff.patch \
  --mode fast
```

## Then

The test that imports the module through `pluralize` is related to the
helper by the weak `helper_owner_call` relation, with evidence naming the
import-time call:
`helper_owner_call: module-level code calls _irregular at import time; the
test imports its module through pluralize (test_pluralize_irregular)`. The
row shows the test's assertion ungraded (oracle strength `unknown`, as for
every caller-reach row since #17855) and reach stays weak.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_mini.py:python_preview:cf49ffec -> weakly_exposed
```

## Must Not

- Report `no_static_path`: the test imports the module, which runs the
  helper at import time.
- Report `exposed`, or credit the `pluralize` assertion as a strong oracle
  for the helper: whether the table write reaches the asserted value is not
  shown statically.
- Claim a runtime mutation outcome from static evidence.
