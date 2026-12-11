<!-- section: Fixed -->
- Rust: when an edit moves the number a comparison tests against (`score >= 70` to `score >= 71`), ripr now asks for a test input the old and the new line treat differently (`score == 70`) instead of an input at the new number. A test at the new number alone no longer reads `exposed`, and a test at a separating input no longer reads as a gap (#19067).
