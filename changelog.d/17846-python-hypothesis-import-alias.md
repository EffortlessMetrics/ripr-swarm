<!-- section: Fixed -->
- Python: Hypothesis `given`, `example` and `settings` imported under an alias (`from hypothesis import given as g`, `import hypothesis as h`) are now recognized, so a property test written that way reports the `property_based_test` limit instead of crediting a branch its strategy never enters as `exposed`, or naming a pytest fixture that does not exist (#17846).
