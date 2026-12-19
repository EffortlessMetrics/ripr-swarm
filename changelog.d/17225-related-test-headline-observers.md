<!-- section: Fixed -->
- Python can name the test that checks a changed boundary even when it uses parametrization or shares its name with an unrelated test. The headline omits a lone test that discards the boundary result and checks a different input (#17225).
- When several TypeScript or JavaScript tests check the same function, `ripr check` can name the one whose exact assertion distinguishes the old and new return values at the changed comparison (#17225).
