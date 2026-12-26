<!-- section: Fixed -->

- Python: changing only the text of a `print(...)` under a loop or an `if` no longer reads `exposed` through an assertion on the function's return value, when no test of the module can read the output. The same holds for a local that only a `print(...)` reads, a store into a parameter after `d = d or {}`, and a store into a `@dataclass` object the test builds. A test that captures the output, runs the package as a program (`python -m pkg`), or uses a helper ripr cannot read, keeps `exposed` (#17962).
