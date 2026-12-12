<!-- section: Fixed -->
- Python: a `>>>` example in a text file that pytest collects through `--doctest-glob` (for example `docs/*.rst`) now counts as reaching the function it imports and calls. Such a change read `no_static_path` and asked for a new test; it now reads `static_unknown`, because the text-file examples are not evaluated (#17649).
