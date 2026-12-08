<!-- section: Docs -->
- The SARIF output docs now say that GitHub code scanning matches alerts by
  the `primaryLocationLineHash` that `upload-sarif` computes, not by ripr's
  `riprFingerprintV1`; that a direct API upload may show duplicate alerts;
  and that `sarif` and `repo-sarif` uploads need distinct `category` values
  (#17458).
