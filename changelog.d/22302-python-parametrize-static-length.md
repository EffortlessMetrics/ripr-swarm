<!-- section: Fixed -->

- Python guided boundary repair now reads static lengths for parametrize rows written as dict-literal `.keys()` / `.values()` / `.items()` views or unfiltered generators over literal collections, so those rows no longer withhold repair when they cannot place the boundary (#22302).