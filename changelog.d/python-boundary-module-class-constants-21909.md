<!-- section: Fixed -->

- Python: credit boundary test inputs held in a stable module `CASES` list for `@pytest.mark.parametrize` and in unrebound test-class constants such as `self.LIMIT` / `TestOk.LIMIT`, while still refusing rebound, mutated, or overridden constants (#21909).