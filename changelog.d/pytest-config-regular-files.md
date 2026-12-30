<!-- section: Fixed -->
- `ripr check` and `ripr pilot` no longer wait forever or use unbounded memory when a pytest configuration beside the tests, a Python source, a compiled `.pyc` or a Cargo configuration file is a named pipe or a link to a device. These files are now read only when they are regular files. (#17514)
