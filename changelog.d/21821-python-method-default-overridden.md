<!-- section: Fixed -->
- Python: a changed default of a method parameter (`def dump(self, n=1)` to `n=2`) no longer reads `exposed` when every test passes that argument, as in `Box().dump(7)`, `b.dump(n=7)`, or a static or class method called as `Box.dump(7)`. A test that calls `Box().dump()` still credits the change, the same way it already worked for plain functions (#21821).
