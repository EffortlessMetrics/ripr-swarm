<!-- section: Fixed -->

- Python: a good test keeps its credit when the project skips or deselects other tests by default. A hook that acts only under an option of the project's own, such as urllib3's `--integration`, no longer puts every test in doubt. Neither does a parametrize row that builds an object of a project class, nor a `monkeypatch.setattr(...)` elsewhere in the test file (#23303).
