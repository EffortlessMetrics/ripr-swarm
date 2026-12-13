<!-- section: Fixed -->
- Editor hover: a finding whose fix instruction is withheld because ripr
  could not work out exactly which check is missing no longer calls it a
  limit of static analysis; it says so and, when related tests are listed,
  to compare them with the changed behavior. A finding that names a static
  limit, or whose source is not a candidate edit target (for example
  deleted on the base side), keeps the static-analysis label (#17414).
