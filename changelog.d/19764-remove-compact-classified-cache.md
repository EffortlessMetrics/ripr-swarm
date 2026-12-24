<!-- section: Changed -->
- Removed the retired compact classified seam cache family from code, generation
  pins, cache export/status selection, tamper-recovery corpus, and docs. Stale
  on-disk `repo-compact-classified-seams*` layers remain removable via
  `ripr cache clear` (#19764).