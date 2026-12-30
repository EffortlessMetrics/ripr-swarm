<!-- section: Fixed -->

- Python operand activation on a raising guard now reads `pytest.raises` calls whose raise comes from the edited `and`/`or` chain, while calls that stop at an earlier guard or mismatch the raised exception stay excluded (#22358).