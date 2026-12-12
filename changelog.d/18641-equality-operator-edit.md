<!-- section: Fixed -->
- Rust: a comparison edited between two operators that agree when the
  operands are equal (`left == right` to `left <= right`) no longer reads
  `exposed` from a test input that sits at equality. Such an input gives the
  same result before and after the edit. The edit is credited only when a
  related input row tells the two comparisons apart, and otherwise reads
  `infection_unknown` and names both comparisons (#18641).
