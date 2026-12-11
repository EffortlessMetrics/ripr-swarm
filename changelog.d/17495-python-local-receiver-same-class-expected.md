<!-- section: Fixed -->
- Python: a method called on a local receiver (`v = Version(5)`) and compared with another instance of the same class (`expected = Version(5, "1")`; `assert v.bump_pre("") == expected`) now reads `exposed`, like the inline `Version(5).bump_pre("")` form. The second construction of the class no longer hides the receiver binding (#17495).
