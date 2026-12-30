<!-- section: Fixed -->
- Python now counts a test that reaches a changed limit through a function that only hands its arguments on, also when that function is in another file, uses other parameter names, or has its result stored before the check. Before, ripr asked for an input such a test already gives (#21491).
