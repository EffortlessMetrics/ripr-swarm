<!-- section: Fixed -->
- Python: a function in a test file that nothing runs (`def spare(): assert total(3) == 0`, never called and not collected) no longer turns a test that cannot tell the versions apart `exposed`. Its body passes no input, so a change such as `size % 3` to `size % 4` under `assert total(2) == 2` reads `weakly_exposed` (#22204).
