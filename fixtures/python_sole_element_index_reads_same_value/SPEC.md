# Fixture: python_sole_element_index_reads_same_value

Spec: RIPR-SPEC-0028

## Given

`join` returns `names[-1]` where it returned `names[0]`, under a guard that
`names` holds exactly one element. `names` is a list the function builds.
The test passes before and after the edit.

## When

`cargo xtask fixtures python_sole_element_index_reads_same_value`

## Then

The finding reads `weakly_exposed`: both lines read the same element, so no
assertion can tell them apart (#20916). It asks for no test input.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:1d1706e0 -> weakly_exposed
```

## Must Not

The exact comparison of the returned element must not make the finding read
`exposed`, and the finding must not ask for a test that cannot exist.
