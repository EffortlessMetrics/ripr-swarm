<!-- section: Fixed -->
- For a change in the `main` function of a binary, `ripr pilot` now asks for a test under `tests/` that runs the program, or for the code to move into a function. It used to ask for a test that calls `main`, which such a test cannot do, also when a test already ran the program (#23143).
