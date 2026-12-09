<!-- section: Fixed -->
- Python: a Hypothesis `@given` test beside an exact-value test no longer turns the finding into `static_unknown` (`property_based_test`). The exact-value test is read on its own, and the finding is `exposed` when that test observes the change; with no such test the limit still applies (#17646).
