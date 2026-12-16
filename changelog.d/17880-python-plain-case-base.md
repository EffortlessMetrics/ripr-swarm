<!-- section: Fixed -->
- Python: a class whose base is a plain project class named `TestCase` (or another unittest case base name), in the test file or imported from a project module, is no longer read as a unittest test class when its name does not start with `Test`. No runner collects it, so the change now reads `no_static_path` instead of `exposed` (#17880).
