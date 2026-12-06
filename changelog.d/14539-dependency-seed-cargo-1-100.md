<!-- section: Internal / CI -->
- The hosted dependency seed reads Cargo 1.100's per-unit build directories,
  requires the 1.100.0 compiler pin, and uses a new seed schema, so no seed
  produced under the 1.95 layout is restored; admission formatting runs and
  binds its receipt to the same 1.100.0 pin (#14539).
