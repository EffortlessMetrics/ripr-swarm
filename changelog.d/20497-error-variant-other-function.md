<!-- section: Fixed -->
- The whole-repo reading behind `ripr pilot`, `ripr repair` and the editor no
  longer counts an exact error assertion on another function as noticing a
  returned error. With `assert_eq!(c(&[]), Err(E::Empty))` and a test that
  only runs `b`, `Err(E::Empty)` in `b` read as noticed, and `ripr repair` on
  its finding ID answered that existing tests already grip the spot. It now
  reads as reached but not noticed, as `ripr check` already said, and the
  refusal names the `ripr agent stub` route. An assertion on the owner itself
  keeps its credit (#20497).
