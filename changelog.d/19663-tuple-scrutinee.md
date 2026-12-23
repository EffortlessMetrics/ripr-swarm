<!-- section: Fixed -->
- A plain tuple scrutinee (`match (k, n)`) now reads each component
  against its parameter's declared type, so a qualified or glob-imported
  variant input keeps its credit while a test-side constant named like
  the variant no longer credits the changed tuple arm (#19663).
