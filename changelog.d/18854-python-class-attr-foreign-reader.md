<!-- section: Fixed -->
- Python: an edited class attribute such as `RATE = 3` -> `4` no longer reads `exposed` because a test calls a same-named method on a different class (`Cart().total()` while `Monthly.total` reads `RATE`). The reading method now has to run on an instance of the edited class (#18854).
