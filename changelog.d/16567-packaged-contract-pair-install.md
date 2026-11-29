<!-- section: Internal / CI -->
- Release qualification now installs the exact packaged `ripr` and
  `ripr-contract` pair by patching Cargo to the extracted packaged contract,
  so a lockstep candidate no longer requires the contract's public registry
  version before no-publish qualification (#16567).
