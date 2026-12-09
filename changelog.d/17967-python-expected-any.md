<!-- section: Fixed -->
- Python: an equality whose expected side is made only of `unittest.mock.ANY` (`f(2) == ANY`, `assertEqual(f(2), mock.ANY)`, `f(2) == {"size": ANY}`, `f(2) == [ANY]`) is now a weak relational check and no longer credits a change as `exposed`. A display that mixes `ANY` with pinned values keeps the exact reading (#17967).
