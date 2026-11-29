<!-- section: Internal / CI -->
- `mechanical_relocation.py apply` now prints each moved test string literal that names the owner's own file. That is the shape of a test that exempts its own path, and after the move it would flag its new test file (#15193).
