<!-- section: Fixed -->
- `ripr pilot` preserves an explicit narrow root while reporting incomplete
  package attribution across JSON, terminal and Markdown output. It withholds
  snapshot comparisons and offers a verified Cargo-root recovery; Agent Status
  rebuilds that command from validated root facts instead of repeating an
  incomplete run or trusting saved command text (#16556).
