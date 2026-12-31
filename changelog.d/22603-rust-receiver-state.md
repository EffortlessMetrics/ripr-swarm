<!-- section: Fixed -->
- Rust: a changed line in a method that takes `&mut self` and returns nothing is no longer reported as a gap when a test calls the method and then compares the same object with an exact assertion. RIPR does not follow the change through the object, so it says it cannot tell and names the test. (#22603)
