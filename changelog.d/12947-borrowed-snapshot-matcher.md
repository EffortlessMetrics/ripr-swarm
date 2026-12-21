<!-- section: Performance -->

- Analysis: snapshot-file name matching no longer allocates a formatted `__<name>` string per candidate stem; it borrows the suffix instead, with identical match results (#12947).
