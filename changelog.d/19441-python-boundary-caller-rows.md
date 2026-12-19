<!-- section: Fixed -->
- Python: the predicate boundary check now counts a strong test that calls a pure same-module forwarder of the changed function (`check(x)` returning `big(x)`). A test such as `assert check(10) is False` for a changed `x > 10` no longer gets the advice to add the input 10 that it already passes; the guarded-arm checks already read forwarders this way (#19441).
