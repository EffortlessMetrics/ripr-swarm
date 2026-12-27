<!-- section: Fixed -->
- Python: a method written under an `if` or `try` in a class body is now read as its own method. A test of any other method of the class no longer makes an edit of it read `exposed`. When two branches define the method, the finding reads `static_unknown` and says so, unless every other version only raises (#21803).
