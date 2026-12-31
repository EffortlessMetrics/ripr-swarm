<!-- section: Changed -->
- `ripr check` on a large Python project is faster on several cores: the files that use, re-export or are imported by a changed file, and the fixtures each test runs under, are now read by all cores instead of one (#20592).
