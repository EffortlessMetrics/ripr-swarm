<!-- section: Fixed -->
- A tuple scrutinee with one deref or borrow component (`match (*k, n)`,
  `match (&k, n)`) now reads that component like a plain `match *k`, so a
  test-side constant named like the variant no longer credits the changed
  tuple arm (#19663).
