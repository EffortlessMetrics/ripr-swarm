<!-- section: Fixed -->
- `ripr check` no longer hangs or uses unbounded memory when a pytest configuration file, a Python source, a compiled `.pyc`, a `package.json` or a Cargo configuration file in the project is a named pipe or a link to a device. These files are now read only when they are regular files. (#17514)
