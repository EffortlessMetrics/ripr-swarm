<!-- section: Internal / CI -->
- The file-policy covered_by builds no longer set an empty
  `RIPR_LIB_TEST_AREAS` when the caller selected nothing. The empty value
  differed from the unset one that the rest of a gates job uses, so Cargo
  recompiled `ripr` and `xtask` twice in every merge-queue gates job (#20303).
