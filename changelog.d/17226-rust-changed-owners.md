<!-- section: Fixed -->
- Rust diffs that change a constant return in many functions reuse the file's line pairs and function indexes. This lets a 1,000-function edit finish within the default analysis budget without changing the line limits or the checks for matching the original function (#17226).
