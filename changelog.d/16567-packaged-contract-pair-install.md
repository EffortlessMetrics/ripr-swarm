<!-- section: Internal / CI -->
- Release qualification now installs the exact packaged `ripr` and
  `ripr-contract` pair by patching Cargo to the extracted packaged contract,
  so a lockstep candidate no longer requires the contract's public registry
  version before no-publish qualification (#16567).
- Qualification retains both package extractions in custody through installed
  execution, binds dependency compiler evidence to the extracted manifest,
  and rejects a companion outside the selected lockstep release (#16567).
- Retained extraction checks reject added files, unlisted directories and
  relocated or linked paths before frozen execution. The installer pins Cargo's
  intermediate build directory to its owned target even when the environment
  supplies another location (#16567).
