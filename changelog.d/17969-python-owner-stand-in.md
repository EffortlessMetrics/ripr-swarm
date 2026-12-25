<!-- section: Fixed -->
- Python preview: an assertion in a test that replaces the changed code in its own body (`m.price = MagicMock(...)`, builtin `setattr`, a `__dict__` store, `patch` imported under another name) is no longer credited as `exposed`; the finding reads `static_unknown` with the `mocked_module` limit (#17969).
