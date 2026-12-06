<!-- section: Changed -->
- The Rust value-fold check for builtin integer names that a file rebinds
  (`type u32 = u8;`) now answers once per owner function instead of masking
  and searching the owner body again for every (seam, test) question (#8664).
