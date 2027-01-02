<!-- section: Fixed -->
- Python preview: when the limit in an `and` or `or` condition changes (`member and total > 100` to `member and total >= 100`), the missing check names the number to test, ``where `total` is 100``, instead of asking for inputs "where `total > 100` and `total >= 100` differ" (#23265).
