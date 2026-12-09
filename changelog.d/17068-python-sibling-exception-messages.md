<!-- section: Fixed -->
- Python message findings recognize when a test replaces the exception class in `setUp` or spells its name with adjacent string literals. A test that checks only a sibling `BaseException` message now receives weak credit for an edit to a different raise (#17068).
