<!-- section: Fixed -->
- Rust: a test file that holds a name such as `größe` no longer makes a test read `exposed` when its constant input gives the same value before and after the change (#21281).
- Python: names such as `größe`, `имя` and `値段` keep the credit that a test with English names gets. A letter that Python folds to another one, such as a fullwidth `ｋ`, still withholds it (#21281).
