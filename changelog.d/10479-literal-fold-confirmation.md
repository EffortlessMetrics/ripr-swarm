<!-- section: Fixed -->
- Keep the folded value of a literal-only integer rewrite among the changed expression's own tokens, so an exact-value assertion that carries it confirms observation as an unrewritten literal of three or more digits already does (#10479).
- Withhold the owner-return pin when an owner-library glob reaches an owner whose returned value is such a rewrite: the pin observes the owner's whole return value and cannot tell that rewrite's equal value from a changed one (#10479).
