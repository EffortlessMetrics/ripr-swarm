<!-- section: Fixed -->
- Python preview: a test that replaces the changed function or method in its own body (`a.make = MagicMock(...)`, builtin `setattr`, a `__dict__` store, `patch` imported under another name, `MonkeyPatch.context()`) is no longer credited as `exposed`; it reads `static_unknown` with the `mocked_module` limit (#17969).
