<!-- section: Fixed -->
- `ripr check` no longer offers a `ripr repair` start that asks for a different value than the check does. For `total >= 100` changed to `total >= 200` the check asks for `total == 100`, but the start asked for 200, where both versions give the same result. The screen now says so and names the value to test (#22981).
