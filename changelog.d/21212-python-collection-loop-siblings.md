<!-- section: Fixed -->
- Python: changing a `for` line that loops over a collection (`for a in attrs:`) no longer turns every other changed line of the same function to "cannot tell". Only the loop line keeps that limit; counted `range` loops keep the wider rule (#21212).
