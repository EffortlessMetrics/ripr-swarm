<!-- section: Fixed -->
- Python: a helper that a class calls from an operator method (`__add__`) is no
  longer `no_static_path` when the tests take both objects they add from a
  `@pytest.mark.parametrize` table, inline or in a module list (#21231).
