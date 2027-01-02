<!-- section: Fixed -->
- Rust: a `matches!` check of an error variant no longer marks a changed error line as noticed when its own call, written in place or bound by a `let`, returns at an earlier guard, even if another, loosely checked call does reach the changed line (#23526).
