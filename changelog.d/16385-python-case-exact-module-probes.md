<!-- section: Fixed -->
- Python analysis matches module names against the directory listing's exact spelling, as CPython does on every platform, so a sibling such as `tests/Helper.py` no longer counts as the `helper` a test imports on macOS or Windows. The same checkout now gives the same Python rows on case-sensitive and case-insensitive filesystems (#16385).
