<!-- section: Fixed -->
- Python: when a change adds a guard such as `if v < 0:`, ripr asks for an input that enters it (`v == -1`), and a test with such an input clears the finding. It used to ask for `v == 0`, which runs the same code before and after the change, and then read that test as closing the gap (#21929).
