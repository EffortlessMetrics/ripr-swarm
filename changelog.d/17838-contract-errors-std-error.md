<!-- section: Added -->
- `ripr::GitCandidateSubjectError` implements `std::error::Error`, so an
  embedder can propagate it with `?` into `Box<dyn Error>` or an error
  library. The other `ripr-contract` error types that render a message do the
  same, and its five public structs that lacked `Debug` now derive it (#17838).
