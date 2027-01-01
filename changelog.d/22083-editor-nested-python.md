<!-- section: Fixed -->
- The editor notices a Python package added or removed below the root, such as
  `libs/a/pyproject.toml` in a Rust repository. Python used to stay off in the
  editor until a restart, while `ripr check` already read the package (#22083).
