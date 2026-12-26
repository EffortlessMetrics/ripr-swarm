# Fixture: python_saved_expected_same_method

Spec: RIPR-SPEC-0238

## Given

`K.size` changes one line. The test saves `expected = k.size()` and asserts `k.size() == expected` with `k = K()`: both sides run the changed method, so the test passes on the old and the new code (#21738).

## When

`cargo xtask fixtures python_saved_expected_same_method`

## Then

The finding is `weakly_exposed`: the comparison relates the method to itself.

Why the cards: the finding keeps a strong oracle that does not discriminate the change, so it carries one repair card.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_ver.py:python_preview:62b08ab3 -> weakly_exposed
```

## Must Not

Report `exposed` from a comparison whose expected value is computed by the changed method.
