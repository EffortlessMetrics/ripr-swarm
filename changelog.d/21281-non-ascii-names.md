<!-- section: Fixed -->
- A name with a letter outside ASCII (`étage`, `日付`) now gets the same verdict as the same code with an ASCII name. The text readers for Rust, Python, TypeScript and JavaScript stopped such a name at the letter, so a change could lose its related test, or skip the check that would have withheld `exposed`. Names spelled with a combining accent are covered too (#21281).
